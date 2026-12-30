//! Local audio comparisons and review decisions. Findings refer to playable paths.
//! The scanner compares decoded audio and titles without modifying the library.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_places::Base;
use console_core_places::Locations;
use console_music_library::Seconds;
use console_music_playback::decoding;
use serde::{Deserialize, Serialize};

use crate::looking::{FileRevision, Song};

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_STEP: u64 = 0x100_0000_01b3;
const MAX_WINDOWS: u32 = 240;
const MAX_BLOCKS: u32 = 2_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the waveform cache is decoded by read_json after its 16 MiB file limit"
)]
pub struct Audio {
  hash: u64,
  millis: u64,
  windows: Vec<Window>,
}

impl Audio {
  pub(crate) fn checksum(&self) -> Result<u64, Never> {
    Ok(self.hash)
  }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Window {
  power: SignalPower,
  motion: RelativeMotion,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(transparent, deny_unknown_fields)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this newtype holds a normalized mean square sample amplitude"
  )
)]
struct SignalPower(f64);

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(transparent, deny_unknown_fields)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this newtype holds a dimensionless ratio of two squared sample sums"
  )
)]
struct RelativeMotion(f64);

#[derive(Default)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this newtype holds a normalized decoded sample amplitude"
  )
)]
struct SampleAmplitude(f64);

#[derive(Default)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "this newtype sums squared normalized sample amplitudes"
  )
)]
struct SquaredSampleSum(f64);

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the waveform cache is decoded by read_json after its 16 MiB file limit"
)]
struct Cached {
  path: String,
  revision: FileRevision,
  audio: Option<Audio>,
}

#[derive(
  Clone,
  Copy,
  Debug,
  PartialEq,
  Eq,
  PartialOrd,
  Ord,
  Deserialize,
  Serialize,
  console_core_words::Words,
)]
pub enum Evidence {
  #[words(label = "Similar title. Listen to compare.")]
  Title,
  #[words(label = "Similar waveform. Listen to compare.")]
  Waveform,
  #[words(label = "Identical decoded audio")]
  IdenticalAudio,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "findings are decoded by read_json after its 16 MiB file limit"
)]
pub struct Finding {
  pub tracks: Vec<FoundTrack>,
  pub evidence: Evidence,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "recording paths enter through the bounded cache or command decoders"
)]
pub struct FoundTrack {
  pub path: String,
  pub revision: Option<FileRevision>,
}

#[derive(Default)]
struct Capture {
  hash: Option<u64>,
  windows: Vec<Window>,
  frames: u64,
  total_micros: u64,
  in_window: u32,
  power: SquaredSampleSum,
  motion: SquaredSampleSum,
  previous: SampleAmplitude,
  blocks: u32,
}

impl Capture {
  fn add(&mut self, block: decoding::Block) -> Result<(), Never> {
    let rate = block.format.rate.max(1);
    let Ok(channels) = index(block.format.channels);
    let Ok((target, mut hash)) = self.add_hash(rate);

    for frame in block.samples.chunks_exact(channels.max(1)) {
      let mut sum = 0.0;

      for sample in frame {
        sum += f64::from(*sample);
        hash = (hash ^ u64::from(sample.to_bits())).wrapping_mul(FNV_STEP);
      }

      let Ok(windows) = console_core_number_conversion::fitted::<_, u32>(self.windows.len());

      match windows.cmp(&MAX_WINDOWS) {
        Ordering::Less => {
          let mono = sum / f64::from(block.format.channels.max(1));
          self.power.0 += mono * mono;
          self.motion.0 += (mono - self.previous.0).powi(2);
          self.previous = SampleAmplitude(mono);
          self.in_window = self.in_window.within_limits_add(1);

          let Ok(()) = self.add_frame(target);
        }
        Ordering::Greater | Ordering::Equal => {}
      }
    }

    self.hash = Some(hash);
    self.add_rate(&block, rate)
  }

  fn add_hash(&mut self, rate: u32) -> Result<(u32, u64), Never> {
    let target = match rate.checked_div(4) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 1,
    }
    .max(1);
    let hash = match self.hash {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => FNV_START,
    };
    Ok((target, hash))
  }

  fn add_frame(&mut self, target: u32) -> Result<(), Never> {
    match self.in_window.cmp(&target) {
      Ordering::Greater | Ordering::Equal => {
        let count = f64::from(self.in_window);
        self.windows.push(Window {
          power: SignalPower(self.power.0 / count),
          motion: RelativeMotion(self.motion.0 / self.power.0.max(1e-12)),
        });
        self.in_window = 0;
        self.power = SquaredSampleSum::default();
        self.motion = SquaredSampleSum::default();
      }
      Ordering::Less => {}
    }

    Ok(())
  }

  fn add_rate(&mut self, block: &decoding::Block, rate: u32) -> Result<(), Never> {
    let Ok(samples) = console_core_number_conversion::fixed_index(block.samples.len());
    let frames = match samples.checked_div(u64::from(block.format.channels.max(1))) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    };
    self.frames = self.frames.within_limits_add(frames);
    self.total_micros = self.total_micros.within_limits_add(
      match frames
        .within_limits_multiply(1_000_000)
        .checked_div(u64::from(rate))
      {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0,
      },
    );
    self.blocks = self.blocks.within_limits_add(1);

    Ok(())
  }

  fn finished(self) -> Result<Option<Audio>, Never> {
    Ok(self.hash.reject(|_| self.frames == 0).map(|hash| Audio {
      hash,
      millis: match self.total_micros.checked_div(1_000) {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0,
      },
      windows: self.windows,
    }))
  }
}

fn measure(
  path: &Path,
  files: &mut impl FileSystem,
) -> Result<Option<Audio>, decoding::Undecoded> {
  let decoding = decoding::opened(path, Seconds(0.0)).run(files)?;
  let captured = iterate(
    (decoding, Capture::default()),
    |(mut decoding_2, mut state)| {
      let Ok(block) =
        console_core_atomic_writes::Effect::run(decoding::Decoding::decoded(), &mut decoding_2);

      match (block, state.blocks < MAX_BLOCKS) {
        (None, _) => {
          let Ok(answer) = state.finished();

          Ok(Step::Halt(answer))
        }
        (Some(block_2), true) => {
          let Ok(()) = state.add(block_2);

          Ok(Step::Again((decoding_2, state)))
        }
        (Some(_), false) => Ok(Step::Halt(None)),
      }
    },
  );

  measure_captured(captured)
}

fn measure_captured(
  captured: core::result::Result<Option<Audio>, console_core_iteration::Endless>,
) -> Result<Option<Audio>, decoding::Undecoded> {
  Ok(match captured {
    Ok(audio) => audio,
    Err(_exhausted) => None,
  })
}

pub fn key(path: &Path) -> Result<String, Never> {
  console_core_file_uniform_resource_locators::url(path)
}

pub(crate) fn hash_key(key: &str) -> Result<u64, Never> {
  Ok(key.bytes().fold(FNV_START, |sum, byte| {
    (sum ^ u64::from(byte)).wrapping_mul(FNV_STEP)
  }))
}

fn cache_path(cache: &Path, key: &str) -> Result<PathBuf, Never> {
  let Ok(hash) = hash_key(key);

  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the filename is a locally formatted 16-digit hash with a fixed extension"
    )
  )]
  Ok(cache.join("waveforms-v1").join(format!("{hash:016x}.json")))
}

#[must_use = "this effect does nothing until it is run"]
pub fn audio_for<'request, Dependency: FileSystem + Reader + Writer>(
  cache: &'request Path,
  song: &'request Song,
) -> impl Effect<Option<Audio>, Never, Dependency> + 'request {
  move |files: &mut Dependency| load_audio(cache, song, files)
}

fn load_audio(
  cache: &Path,
  song: &Song,
  files: &mut (impl FileSystem + Reader + Writer),
) -> Result<Option<Audio>, Never> {
  let Ok(revision) = song.revision();
  let expected = match revision {
    Some(revision_2) => revision_2,
    None => return Ok(None),
  };
  let Ok(path) = key(&song.path);
  let Ok(at) = cache_path(cache, &path);

  let Ok(stored) = read_json::<Cached, _>(&at).run(files);

  match stored.reject(|cached| (&cached.path, &cached.revision) != (&path, &expected)) {
    Some(cached) => return Ok(cached.audio),
    None => {}
  }

  measure_revision(song, expected, path, &at, files)
}

fn measure_revision(
  song: &Song,
  expected: FileRevision,
  path: String,
  at: &Path,
  files: &mut (impl FileSystem + Reader + Writer),
) -> Result<Option<Audio>, Never> {
  let audio = match measure(&song.path, files) {
    Ok(audio) => audio,
    Err(fault) => {
      console_core_logging::debug!("cannot compare audio in {}: {fault}", song.path.display());

      None
    }
  };
  let Ok(after) = FileRevision::of(&song.path).run(files);

  match after.reject(|current| *current != expected) {
    Some(current) => {
      let saved = Cached {
        path,
        revision: current,
        audio,
      };
      let Ok(()) = record(at, &saved).run(files);

      Ok(saved.audio)
    }
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn read_json<Value: serde::de::DeserializeOwned, Dependency: Reader>(
  path: &Path,
) -> impl Effect<Option<Value>, Never, Dependency> {
  move |files: &mut Dependency| parse_file(path, files)
}

fn parse_file<Value: serde::de::DeserializeOwned>(
  path: &Path,
  files: &mut impl Reader,
) -> Result<Option<Value>, Never> {
  let bytes = match read_bytes(path).run(files) {
    Ok(bytes) => bytes,
    Err(fault) => {
      match fault.kind().cmp(&ErrorKind::NotFound) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => {
          console_core_logging::warn!("could not open {}: {fault}", path.display())
        }
      }

      return Ok(None);
    }
  };

  parse_from_slice(path, &bytes)
}

fn parse_from_slice<Value: serde::de::DeserializeOwned>(
  path: &Path,
  bytes: &[u8],
) -> Result<Option<Value>, Never> {
  match serde_json::from_slice(bytes) {
    Ok(value) => Ok(Some(value)),
    Err(fault) => {
      console_core_logging::warn!("could not read {}: {fault}", path.display());

      Ok(None)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn record<'request, Dependency: Writer>(
  at: &'request Path,
  data: &'request impl Serialize,
) -> impl Effect<(), Never, Dependency> + 'request {
  move |files: &mut Dependency| {
    match write_json(at, data).run(files) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not save {}: {fault}", at.display()),
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn write_json<'request, Dependency: Writer>(
  at: &'request Path,
  data: &'request (impl Serialize + ?Sized),
) -> impl Effect<(), io::Error, Dependency> + 'request {
  move |files: &mut Dependency| {
    let bytes = serde_json::to_vec(data).map_err(io::Error::other)?;
    whole_with_folders(at, &bytes)
      .run(files)
      .map_err(io::Error::other)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn remove<Dependency: FileSystem>(
  at: &Path,
) -> impl Effect<(), io::Error, Dependency> {
  filesystem::remove_file_if_present(at)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn forget<'request, Dependency: FileSystem + Reader + Writer>(
  cache: &'request Path,
  removed: &'request BTreeSet<String>,
) -> impl Effect<(), io::Error, Dependency> + 'request {
  move |files: &mut Dependency| forget_removed(cache, removed, files)
}

fn forget_removed(
  cache: &Path,
  removed: &BTreeSet<String>,
  files: &mut (impl FileSystem + Reader + Writer),
) -> io::Result<()> {
  for path in removed {
    forget_track(cache, path, files)?;
  }

  prune_findings(cache, removed, files)
}

fn forget_track(
  cache: &Path,
  path: &str,
  files: &mut (impl FileSystem + Reader + Writer),
) -> io::Result<()> {
  let Ok(at) = cache_path(cache, path);
  let Ok(stored) = read_json::<Cached, _>(&at).run(files);

  match stored.reject(|saved| saved.path != path) {
    Some(_matching) => remove(&at).run(files),
    None => Ok(()),
  }
}

fn prune_findings(
  cache: &Path,
  removed: &BTreeSet<String>,
  files: &mut (impl Reader + Writer),
) -> io::Result<()> {
  let at = cache.join(FINDINGS_FILE);

  let Ok(stored) = read_json::<Vec<Finding>, _>(&at).run(files);

  match stored {
    Some(mut findings) => {
      for finding in &mut findings {
        finding
          .tracks
          .retain(|track| !removed.contains(&track.path));
      }

      findings.retain(|finding| finding.tracks.len() >= 2);
      write_json(&at, &findings).run(files)
    }
    None => Ok(()),
  }
}

pub(crate) const FINDINGS_FILE: &str = "findings-v2.json";

#[must_use = "this effect does nothing until it is run"]
pub fn findings<Places: Locations, Files: Reader>()
-> impl Effect<Option<Vec<Finding>>, Never, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let Ok(cache) = Base::Cache.ours().run(places);

    match cache {
      Some(root) => read_json(&root.join("music").join(FINDINGS_FILE)).run(files),
      None => Ok(None),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn save<'request, Dependency: Writer>(
  cache: &'request Path,
  findings: &'request [Finding],
) -> impl Effect<(), io::Error, Dependency> + 'request {
  move |files: &mut Dependency| write_json(&cache.join(FINDINGS_FILE), findings).run(files)
}

fn normalized(said: &str) -> Result<String, Never> {
  Ok(
    said
      .chars()
      .reject(|word| !word.is_alphanumeric())
      .flat_map(char::to_lowercase)
      .collect(),
  )
}

fn base_title(raw: &str) -> Result<String, Never> {
  let parts = raw
    .rsplit_once(" (")
    .or_else(|| raw.rsplit_once(" ["))
    .or_else(|| raw.rsplit_once(" - "));
  let base = match parts {
    Some((title, qualifier)) => {
      let suffix = qualifier.to_lowercase();

      match [
        "live",
        "remaster",
        "edit",
        "version",
        "mix",
        "demo",
        "acoustic",
        "instrumental",
      ]
      .iter()
      .any(|mark| suffix.contains(mark))
      .then_some(title)
      {
        Some(base) => base,
        None => raw,
      }
    }
    None => raw,
  };

  normalized(base)
}

fn same_waveform(a: &Audio, b: &Audio) -> Result<Option<Evidence>, Never> {
  match (matches!(
    (a.hash == b.hash, a.millis.abs_diff(b.millis)),
    (true, 0..=5)
  ))
  .then_some(Evidence::IdenticalAudio)
  {
    Some(evidence) => return Ok(Some(evidence)),
    None => {}
  }

  same_waveform_abs_diff(a, b)
}

fn same_waveform_abs_diff(a: &Audio, b: &Audio) -> Result<Option<Evidence>, Never> {
  match a.millis.abs_diff(b.millis) {
    0..=1_500 => {}
    1_501.. => return Ok(None),
  }

  for shift in 0..=4 {
    let Ok(forward) = resembles(a.windows.iter().skip(shift).zip(&b.windows));
    let Ok(back) = resembles(a.windows.iter().zip(b.windows.iter().skip(shift)));

    match (forward, back) {
      (Resemblance::Match, _) | (_, Resemblance::Match) => return Ok(Some(Evidence::Waveform)),
      (Resemblance::Difference, Resemblance::Difference) => {}
    }
  }

  Ok(None)
}

enum Resemblance {
  Match,
  Difference,
}

fn resembles<'a>(
  windows: impl Iterator<Item = (&'a Window, &'a Window)>,
) -> Result<Resemblance, Never> {
  let mut used = 0_u32;
  let mut total = 0.0;
  let mut squares = 0.0;
  let mut shape = 0.0;
  let mut variation = 0.0;
  let mut level_sum = 0.0;

  for (a, b) in windows.reject(|(left, right)| {
    ![left.power.0, right.power.0]
      .into_iter()
      .all(|power| power > 1e-8)
  }) {
    let level = a.power.0.log10();
    let difference = level - b.power.0.log10();
    used = used.within_limits_add(1);
    total += difference;
    squares += difference * difference;
    level_sum += level;
    variation += level * level;
    shape += (a.motion.0 - b.motion.0).abs();
  }

  let n = f64::from(used.max(1));

  let matched = match used {
    0..32 => false,
    _ => {
      let variance = variation / n - (level_sum / n).powi(2);
      let error_variance = squares / n - (total / n).powi(2);
      [variance >= 0.025, error_variance < 0.012, shape / n < 0.065]
        .into_iter()
        .all(core::convert::identity)
    }
  };

  Ok(Resemblance::from(matched))
}

pub fn compare(songs: &[Song], audio: &[Option<Audio>]) -> Result<Vec<Finding>, Never> {
  let mut titles: BTreeMap<String, Vec<u64>> = BTreeMap::new();
  let mut lengths: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
  let mut edges: Vec<Vec<(u64, Evidence)>> = vec![Vec::new(); songs.len()];

  for (at, song) in songs.iter().enumerate() {
    let Ok(track) = fixed_index(at);
    let Ok(mut similar) = matching_titles(track, song, &mut titles);
    let Ok(()) = matching_audio(track, audio, &mut lengths, &mut similar);
    let Ok(()) = connect(track, similar, &mut edges);
  }

  groups(songs, &edges)
}

fn matching_titles(
  track: u64,
  song: &Song,
  titles: &mut BTreeMap<String, Vec<u64>>,
) -> Result<BTreeMap<u64, Evidence>, Never> {
  let Ok(title) = song.says();
  let Ok(base) = base_title(title);
  let Ok(artist) = normalized(&song.tags.artist);
  let mut similar = BTreeMap::new();

  match (base.chars().nth(3).is_some()).then_some(base) {
    Some(normalized_title) => {
      let titled = titles
        .entry(format!("{artist}/{normalized_title}"))
        .or_default();
      similar.extend(titled.iter().map(|other| (*other, Evidence::Title)));
      titled.push(track);
    }
    None => {}
  }

  Ok(similar)
}

fn matching_audio(
  track: u64,
  audio: &[Option<Audio>],
  lengths: &mut BTreeMap<u64, Vec<u64>>,
  similar: &mut BTreeMap<u64, Evidence>,
) -> Result<(), Never> {
  let Ok(at) = index(track);

  match audio.get(at).and_then(Option::as_ref) {
    Some(captured) => {
      let Ok(second) = compare_for_captured(captured);
      let nearby = lengths.range(second.within_limits_subtract(2)..=second.within_limits_add(2));
      let Ok(()) = link_waveforms(
        similar,
        audio,
        captured,
        nearby.flat_map(|(_, items)| items),
      );
      lengths.entry(second).or_default().push(track);
    }
    None => {}
  }

  Ok(())
}

fn connect(
  track: u64,
  similar: BTreeMap<u64, Evidence>,
  edges: &mut [Vec<(u64, Evidence)>],
) -> Result<(), Never> {
  let Ok(at) = index(track);

  for (other, evidence) in similar {
    match edges.get_mut(at) {
      Some(current) => current.push((other, evidence)),
      None => {}
    }

    let Ok(neighbor) = index(other);

    match edges.get_mut(neighbor) {
      Some(neighbor_2) => neighbor_2.push((track, evidence)),
      None => {}
    }
  }

  Ok(())
}

fn compare_for_captured(captured: &Audio) -> Result<u64, Never> {
  Ok(match captured.millis.checked_div(1_000) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => 0,
  })
}

fn link_waveforms<'a>(
  similar: &mut BTreeMap<u64, Evidence>,
  audio: &[Option<Audio>],
  captured: &Audio,
  nearby: impl Iterator<Item = &'a u64>,
) -> Result<(), Never> {
  for other in nearby {
    let Ok(at) = index(*other);
    let prior = match audio.get(at).and_then(Option::as_ref) {
      Some(prior) => prior,
      None => continue,
    };
    let Ok(wave) = same_waveform(captured, prior);

    match wave {
      Some(evidence) => {
        let _replaced = similar.insert(*other, evidence);
      }
      None => {}
    }
  }

  Ok(())
}

fn groups(songs: &[Song], edges: &[Vec<(u64, Evidence)>]) -> Result<Vec<Finding>, Never> {
  let mut seen = BTreeSet::new();
  let mut findings = Vec::new();

  for (at, _links) in edges
    .iter()
    .enumerate()
    .reject(|(_, links)| links.is_empty())
  {
    let Ok(track) = fixed_index(at);

    let first = match seen.insert(track).then_some(track) {
      Some(first) => first,
      None => continue,
    };

    let grouped = component(first, seen, songs, edges);

    match grouped {
      Ok((finding, visited)) => {
        findings.push(finding);
        seen = visited;
      }
      Err(_exhausted) => return Ok(findings),
    }
  }

  Ok(findings)
}

fn component(
  first: u64,
  seen: BTreeSet<u64>,
  songs: &[Song],
  edges: &[Vec<(u64, Evidence)>],
) -> Result<(Finding, BTreeSet<u64>), console_core_iteration::Endless> {
  let start = (
    VecDeque::from([first]),
    Vec::new(),
    Evidence::IdenticalAudio,
    seen,
  );
  iterate(
    start,
    |(mut waiting, mut tracks, mut evidence, mut seen_2)| {
      let next = match waiting.pop_front() {
        Some(item) => item,
        None => return Ok(Step::Halt((Finding { tracks, evidence }, seen_2))),
      };
      let Ok(item) = index(next);

      match songs.get(item) {
        Some(song) => {
          let Ok(path) = key(&song.path);
          let Ok(revision) = song.revision();
          tracks.push(FoundTrack { path, revision });
        }
        None => {}
      }

      for (other, why) in edges.get(item).into_iter().flatten() {
        evidence = evidence.min(*why);

        waiting.extend(seen_2.insert(*other).then_some(*other));
      }

      Ok(Step::Again((waiting, tracks, evidence, seen_2)))
    },
  )
}

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, Reader, Writer, read_bytes, whole_with_folders};

impl From<bool> for Resemblance {
  fn from(matched: bool) -> Self {
    match matched {
      true => Self::Match,
      false => Self::Difference,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_music_playback::tags::Tags;

  struct Title<'a>(&'a str);

  fn song(name: &str, title: Title<'_>) -> Result<Song, Never> {
    let path = PathBuf::from(format!("/music/{name}.flac"));
    let Ok(mut song) = Song::of(&path);
    song.tags = Tags {
      title: title.0.to_owned(),
      artist: "Performer".to_owned(),
      ..Tags::default()
    };

    Ok(song)
  }

  #[test]
  fn renamed_copies_and_potential_recording_versions_are_reviewed() {
    let Ok(one) = song("track", Title("Example"));
    let Ok(two) = song("renamed", Title("Another Name"));
    let Ok(three) = song("live", Title("Example (Live)"));
    let audio = Audio {
      hash: 78,
      millis: 10_000,
      windows: Vec::new(),
    };
    let files = [one, two, three];
    let Ok(found) = compare(&files, &[Some(audio.clone()), Some(audio), None]);

    match found.as_slice() {
      [group] => {
        assert_eq!(group.tracks.len(), 3);
        assert_eq!(group.evidence, Evidence::Title);
      }
      _ => assert_eq!(found.len(), 1),
    }

    let audio_2 = Audio {
      hash: 82,
      millis: 10_000,
      windows: Vec::new(),
    };
    let exact = [files.first(), files.get(1)]
      .into_iter()
      .flatten()
      .cloned()
      .collect::<Vec<_>>();
    let Ok(only_copies) = compare(&exact, &[Some(audio_2.clone()), Some(audio_2)]);
    let evidence = only_copies.first().map(|group| group.evidence);
    assert_eq!(evidence, Some(Evidence::IdenticalAudio));
  }
}
