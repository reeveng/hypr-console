//! Suggested library metadata is reviewed before it is stored as a local overlay.

use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_operating_system_wall_clock::{WallClock, wall_time};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_core_places::Locations;
use console_music_playback::tags::Album;
use console_waiting::{Schedule, clock::Clock, until_some_handed_result};
use serde::{Deserialize, Serialize};

use crate::album_art::ArtworkProcesses;
use crate::looking::{FileRevision, Song};
use crate::review::{Audio, FoundTrack};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "metadata caches are decoded by read_json after its 16 MiB file limit"
)]
pub struct Tags {
  pub artist: String,
  pub title: String,
  pub album: String,
  album_artist: String,
  release: String,
  disc: Option<u32>,
  track: Option<u32>,
}

#[derive(
  Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, console_core_words::Words,
)]
pub enum Source {
  #[words(label = "Same decoded audio")]
  Audio,
  #[words(label = "Filename matches a local track")]
  Filename,
  #[words(label = "MusicBrainz candidate")]
  MusicBrainz,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
  pub file: FoundTrack,
  pub tags: Tags,
  pub source: Source,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "music-index decodes the argument with an explicit 128 KiB limit"
)]
pub struct Search {
  pub file: FoundTrack,
  title: String,
  artist: String,
}

pub enum Metadata {
  Incomplete,
  Complete,
}

pub fn missing(song: &Song) -> Result<Metadata, Never> {
  Ok(match (song.tags.title.trim(), song.tags.artist.trim()) {
    ("", _) | (_, "") => Metadata::Incomplete,
    (_title, _artist) => Metadata::Complete,
  })
}

fn words(text: &str) -> Result<String, Never> {
  Ok(
    text
      .split_whitespace()
      .collect::<Vec<_>>()
      .join(" ")
      .to_lowercase(),
  )
}

pub fn query(song: &Song) -> Result<Search, Never> {
  let Ok(path) = crate::review::key(&song.path);
  let Ok(revision) = song.revision();
  let Ok((artist, title)) = query_artist(song);
  let artist_3 = match song.tags.artist.trim() {
    "" => artist.trim(),
    artist_2 => artist_2,
  };
  let title_3 = match song.tags.title.trim() {
    "" => title.trim(),
    title_2 => title_2,
  };

  Ok(Search {
    file: FoundTrack { path, revision },
    title: title_3.to_owned(),
    artist: artist_3.to_owned(),
  })
}

fn query_artist(song: &Song) -> Result<(&str, &str), Never> {
  let separated = song
    .name
    .split_once(" - ")
    .or_else(|| song.name.split_once(" — "));
  Ok(match separated {
    Some((artist, title)) => (artist, title),
    None => ("", song.name.as_str()),
  })
}

fn tagged(song: &Song) -> Result<Tags, Never> {
  Ok(Tags {
    artist: song.tags.artist.clone(),
    title: song.tags.title.clone(),
    album: song.tags.album.title.clone(),
    album_artist: song.tags.album.artist.clone(),
    release: song.tags.album.release_id.clone(),
    disc: song.tags.album.disc,
    track: song.tags.album.track,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn local<'request, Dependency: Writer>(
  cache: &'request Path,
  songs: &'request [Song],
  audio: &'request [Option<Audio>],
) -> impl Effect<(), Never, Dependency> + 'request {
  move |files: &mut Dependency| {
    let Ok(suggestions) = local_suggestions(songs, audio);
    crate::review::record(&cache.join("metadata-suggestions-v1.json"), &suggestions).run(files)
  }
}

fn local_suggestions(songs: &[Song], audio: &[Option<Audio>]) -> Result<Vec<Proposal>, Never> {
  let Ok(Candidates { by_audio, by_name }) = candidates(songs, audio);
  let mut suggestions = Vec::new();

  for (song, audio_4) in songs.iter().zip(audio) {
    match missing(song) {
      Ok(Metadata::Incomplete) => {}
      Ok(Metadata::Complete) => continue,
    }

    let Ok(query) = query(song);
    let wave = audio_4.as_ref().and_then(|audio_5| {
      let Ok(key) = audio_5.checksum();

      by_audio.get(&key)
    });
    let Ok(()) = local_suggestions_for_audio(&by_name, &mut suggestions, &query, wave);
  }

  Ok(suggestions)
}

struct Candidates {
  by_audio: BTreeMap<u64, BTreeSet<Tags>>,
  by_name: BTreeMap<(String, String), BTreeSet<Tags>>,
}

fn candidates(songs: &[Song], audio: &[Option<Audio>]) -> Result<Candidates, Never> {
  let mut by_audio = BTreeMap::<u64, BTreeSet<Tags>>::new();
  let mut by_name = BTreeMap::<(String, String), BTreeSet<Tags>>::new();

  for (song, audio_2) in songs.iter().zip(audio) {
    match missing(song) {
      Ok(Metadata::Incomplete) => continue,
      Ok(Metadata::Complete) => {}
    }

    let Ok(tags) = tagged(song);
    let Ok(artist) = words(&tags.artist);
    let Ok(title) = words(&tags.title);
    by_name
      .entry((artist, title))
      .or_default()
      .insert(tags.clone());

    match audio_2 {
      Some(audio_3) => {
        let Ok(key) = audio_3.checksum();
        let _known = by_audio.entry(key).or_default().insert(tags);
      }
      None => {}
    }
  }

  Ok(Candidates { by_audio, by_name })
}

fn local_suggestions_for_audio(
  by_name: &BTreeMap<(String, String), BTreeSet<Tags>>,
  suggestions: &mut Vec<Proposal>,
  query: &Search,
  wave: Option<&BTreeSet<Tags>>,
) -> Result<(), Never> {
  let (candidates, source) = match wave {
    Some(candidates) => (Some(candidates), Source::Audio),
    None => {
      let Ok(artist) = words(&query.artist);
      let Ok(title) = words(&query.title);

      (by_name.get(&(artist, title)), Source::Filename)
    }
  };

  for tags in candidates.into_iter().flatten().take(4) {
    suggestions.push(Proposal {
      file: query.file.clone(),
      tags: tags.clone(),
      source,
    });
  }

  Ok(())
}

pub struct LocalMetadata;

impl LocalMetadata {
  pub fn run<Value, Error>(
    effect: impl Effect<Value, Error, (LocalPlaces, console_core_atomic_writes::LocalFiles)>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>()
  -> impl Effect<(LocalPlaces, console_core_atomic_writes::LocalFiles), Error, ()> {
    |_: &mut ()| Ok((LocalPlaces, console_core_atomic_writes::LocalFiles))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn local_results<Places: Locations, Files: Reader>()
-> impl Effect<Vec<Proposal>, Never, (Places, Files)> {
  |(places, files): &mut (Places, Files)| {
    let Ok(cache) = Base::Cache.ours().run(places);

    let proposals = match cache {
      Some(root) => {
        let Ok(proposals) =
          crate::review::read_json(&root.join("music").join("metadata-suggestions-v1.json"))
            .run(files);

        proposals
      }
      None => None,
    };
    Ok(match proposals {
      Some(proposals_2) => proposals_2,
      None => Vec::new(),
    })
  }
}

enum Store {
  Online,
  Accepted,
}

struct RecordName(String);

impl AsRef<Path> for RecordName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn stored_path(
  path: &str,
  store: Store,
  places: &mut impl Locations,
) -> Result<Option<PathBuf>, Never> {
  let base = match store {
    Store::Online => Base::Cache,
    Store::Accepted => Base::State,
  };
  let Ok(root) = base.ours().run(places);
  let Ok(key) = crate::review::hash_key(path);
  let name = RecordName(format!("{key:016x}.json"));

  Ok(root.map(|home| {
    let music = home.join("music");

    match store {
      Store::Online => music.join("metadata-search-v1").join(name),
      Store::Accepted => music.join("accepted-metadata-v1").join(name),
    }
  }))
}

fn lock(cache: &Path, files: &mut (impl FileSystem + Writer)) -> io::Result<std::fs::File> {
  filesystem::create_folders(cache).run(files)?;
  let guard = open_lock_file(&cache.join("metadata.lock")).run(files)?;
  run_shared(filesystem::lock(), &guard)?;

  Ok(guard)
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn forget<'request, Places: Locations, Files: FileSystem + Reader + Writer>(
  cache: &'request Path,
  removed: &'request BTreeSet<String>,
) -> impl Effect<(), io::Error, (Places, Files)> + 'request {
  move |(places, files): &mut (Places, Files)| forget_removed(cache, removed, places, files)
}

fn forget_removed(
  cache: &Path,
  removed: &BTreeSet<String>,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Reader + Writer),
) -> io::Result<()> {
  let _guard = lock(cache, files)?;

  for path in removed {
    let Ok(online) = stored_path(path, Store::Online, places);
    let Ok(accepted) = stored_path(path, Store::Accepted, places);

    remove_track_record::<Vec<Proposal>>(online, files, |saved| {
      saved.iter().all(|proposal| proposal.file.path == *path)
    })?;
    remove_track_record::<Proposal>(accepted, files, |saved| saved.file.path == *path)?;
  }

  prune_suggestions(cache, removed, files)
}

fn prune_suggestions(
  cache: &Path,
  removed: &BTreeSet<String>,
  files: &mut (impl Reader + Writer),
) -> io::Result<()> {
  let at = cache.join("metadata-suggestions-v1.json");

  match crate::review::read_json::<Vec<Proposal>, _>(&at).run(files) {
    Ok(Some(mut proposals)) => {
      proposals.retain(|proposal| !removed.contains(&proposal.file.path));
      crate::review::write_json(&at, &proposals).run(files)
    }
    Ok(None) => Ok(()),
  }
}

fn remove_track_record<Record: serde::de::DeserializeOwned>(
  at: Option<PathBuf>,
  files: &mut (impl FileSystem + Reader + Writer),
  belongs_to_track: impl FnOnce(&Record) -> bool,
) -> io::Result<()> {
  let path = match at {
    Some(path) => path,
    None => return Ok(()),
  };
  let Ok(saved) = crate::review::read_json::<Record, _>(&path).run(files);

  match saved.reject(|item| !belongs_to_track(item)) {
    Some(_record) => crate::review::remove(&path).run(files),
    None => Ok(()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn online_results<Places: Locations, Files: Reader>(
  file: &FoundTrack,
) -> impl Effect<Option<Vec<Proposal>>, Never, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let Ok(path) = stored_path(&file.path, Store::Online, places);
    let candidates = match path {
      Some(at) => crate::review::read_json::<Vec<Proposal>, _>(&at).run(files)?,
      None => None,
    };

    Ok(candidates.map(|found| {
      found
        .into_iter()
        .reject(|item| item.file != *file)
        .collect()
    }))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn apply<Places: Locations, Files: FileSystem + Writer>(
  choice: &Proposal,
) -> impl Effect<(), io::Error, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| save_choice(choice, places, files)
}

fn save_choice(
  choice: &Proposal,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Writer),
) -> io::Result<()> {
  let Ok(cache) = Base::Cache.ours().run(places);
  let _guard = match cache {
    Some(root) => {
      let opened = lock(&root.join("music"), files)?;
      Some(opened)
    }
    None => None,
  };
  validate(&choice.file, files)?;
  let Ok(at) = stored_path(&choice.file.path, Store::Accepted, places);
  let destination = at.ok_or_else(|| io::Error::other("metadata state directory unavailable"))?;

  crate::review::write_json(&destination, choice).run(files)
}

fn validate(file: &FoundTrack, files: &mut impl FileSystem) -> io::Result<()> {
  let Ok(decoded) = console_core_file_uniform_resource_locators::path(&file.path);
  let path = decoded.ok_or_else(|| io::Error::other("invalid recording path"))?;
  let Ok(now) = FileRevision::of(&path).run(files);

  match now.reject(|current| Some(*current) != file.revision) {
    Some(FileRevision { .. }) => Ok(()),
    None => Err(io::Error::other("recording changed before review")),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn apply_saved<Places: Locations, Files: Reader>(
  songs: &mut [Song],
) -> impl Effect<(), Never, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| apply_overlays(songs, places, files)
}

fn apply_overlays(
  songs: &mut [Song],
  places: &mut impl Locations,
  files: &mut impl Reader,
) -> Result<(), Never> {
  for song in songs {
    match missing(song) {
      Ok(Metadata::Incomplete) => {}
      Ok(Metadata::Complete) => continue,
    }

    let Ok(saved) = accepted_tags(song, places, files);

    match saved {
      Some(tags) => {
        let Ok(()) = overlay(song, tags);
      }
      None => {}
    }
  }

  Ok(())
}

fn accepted_tags(
  song: &Song,
  places: &mut impl Locations,
  files: &mut impl Reader,
) -> Result<Option<Tags>, Never> {
  let Ok(query) = query(song);
  let Ok(location) = stored_path(&query.file.path, Store::Accepted, places);
  let stored = match location {
    Some(at) => crate::review::read_json::<Proposal, _>(&at).run(files)?,
    None => None,
  };

  Ok(
    stored
      .reject(|proposal| proposal.file != query.file)
      .map(|proposal| proposal.tags),
  )
}

fn overlay(song: &mut Song, tags: Tags) -> Result<(), Never> {
  song.tags.title = tags.title;
  song.tags.artist = tags.artist;

  match (
    song.tags.album.title.as_str(),
    (!tags.album.is_empty()).then_some(tags.album),
  ) {
    ("", Some(title)) => {
      song.tags.album = Album {
        title,
        artist: tags.album_artist,
        release_id: tags.release,
        disc: tags.disc,
        track: tags.track,
      };
    }
    (_existing, _) => {}
  }

  Ok(())
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz includes response counts and offsets, and curl bounds the response body"
)]
struct Response {
  recordings: Vec<Recording>,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz includes recording metadata outside the fields used here, and curl bounds the response body"
)]
struct Recording {
  title: String,
  score: u32,
  #[serde(default, rename = "artist-credit")]
  artist: Vec<Credit>,
  #[serde(default)]
  releases: Vec<Release>,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz includes artist metadata outside the credit text used here, and curl bounds the response body"
)]
struct Credit {
  name: String,
  #[serde(default)]
  joinphrase: String,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz includes release metadata outside the title used here, and curl bounds the response body"
)]
struct Release {
  title: String,
}

fn candidate(recording: Recording, search: &Search) -> Result<Option<Tags>, Never> {
  let artist: String = recording
    .artist
    .into_iter()
    .flat_map(|credit| [credit.name, credit.joinphrase])
    .collect();
  let Ok(title) = words(&recording.title);
  let Ok(search_title) = words(&search.title);
  let Ok(known_artist) = words(&artist);
  let Ok(search_artist) = words(&search.artist);
  let possible = match (recording.score, title == search_title, artist.is_empty()) {
    (90.., true, false) => match search.artist.as_str() {
      "" => true,
      _ => known_artist == search_artist,
    },
    _ => false,
  };

  Ok(
    possible
      .then_some(recording.releases)
      .map(|possible_recording| {
        let Ok(album) = single_album(possible_recording);

        Tags {
          title: recording.title,
          artist,
          album,
          album_artist: String::new(),
          release: String::new(),
          disc: None,
          track: None,
        }
      }),
  )
}

fn single_album(releases: Vec<Release>) -> Result<String, Never> {
  let mut titles = releases.into_iter().map(|release| release.title);
  let first = match titles.next() {
    Some(title) => title,
    None => return Ok(String::new()),
  };
  let same = titles.all(|title| title == first);

  Ok(
    same
      .then_some(first)
      .map_or_else(String::new, |title| title),
  )
}

fn distinct_candidate(
  recording: Recording,
  search: &Search,
  seen: &mut BTreeSet<Tags>,
) -> Result<Option<Tags>, Never> {
  let Ok(found) = candidate(recording, search);

  Ok(match found {
    Some(tags) => seen.insert(tags.clone()).then_some(tags),
    None => None,
  })
}

fn proposals(response: Response, search: &Search) -> Result<Vec<Proposal>, Never> {
  let mut seen = BTreeSet::new();
  let mut proposals = Vec::new();

  for recording in response.recordings {
    let Ok(distinct) = distinct_candidate(recording, search, &mut seen);
    let proposed = match distinct {
      Some(proposed) => proposed,
      None => continue,
    };
    proposals.push(Proposal {
      file: search.file.clone(),
      tags: proposed,
      source: Source::MusicBrainz,
    });

    match proposals.len() {
      5 => break,
      _ => {}
    }
  }

  Ok(proposals)
}

fn request_slot(
  cache: &Path,
  wall_clock: &impl WallClock,
  waiting: &mut impl Clock,
  files: &mut (impl FileSystem + Writer),
) -> io::Result<std::fs::File> {
  let Ok(patience) = Schedule::asking_every(Duration::from_secs(45), Duration::from_millis(150));
  let mut handed = files;
  let available = console_waiting::Effect::run(
    until_some_handed_result(patience, &mut handed, |storage| {
      use crate::album_art::RequestSlot;

      let Ok(observed) = run_shared(wall_time(), wall_clock);
      let slot = crate::album_art::requests(cache, observed).run(*storage)?;

      Ok::<_, io::Error>(match slot {
        RequestSlot::Granted(lock) => Some(lock),
        RequestSlot::Busy | RequestSlot::CoolingDown => None,
      })
    }),
    waiting,
  )?;

  available.ok_or_else(|| io::Error::other("MusicBrainz request limit did not clear in time"))
}

pub struct SearchServices<Places, Files, Processes, Wall, Waiting> {
  pub places: Places,
  pub files: Files,
  pub processes: Processes,
  pub wall_clock: Wall,
  pub waiting: Waiting,
}

#[must_use = "this effect does nothing until it is run"]
pub fn search<
  Places: Locations,
  Files: FileSystem + Writer,
  Processes: ArtworkProcesses,
  Wall: WallClock,
  Waiting: Clock,
>(
  search: &Search,
) -> impl Effect<(), io::Error, SearchServices<Places, Files, Processes, Wall, Waiting>> {
  move |services: &mut SearchServices<Places, Files, Processes, Wall, Waiting>| {
    lookup(search, services)
  }
}

fn lookup(
  search: &Search,
  services: &mut SearchServices<
    impl Locations,
    impl FileSystem + Writer,
    impl ArtworkProcesses,
    impl WallClock,
    impl Clock,
  >,
) -> io::Result<()> {
  let Ok(destination) = stored_path(&search.file.path, Store::Online, &mut services.places);
  let at = destination.ok_or_else(|| io::Error::other("metadata cache is unavailable"))?;
  let Ok(cache) = Base::Cache.ours().run(&mut services.places);
  let root = cache.ok_or_else(|| io::Error::other("music cache is unavailable"))?;
  let _guard = request_slot(
    &root.join("music").join("album-art-v2"),
    &services.wall_clock,
    &mut services.waiting,
    &mut services.files,
  )?;
  let bytes = recording_search(search, &mut services.processes)?;
  save_proposals(&root, &at, &search.file, &bytes, &mut services.files)
}

fn recording_search(
  search: &Search,
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Vec<u8>> {
  let quote = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
  let title = quote(&search.title);
  let artist = quote(&search.artist);
  let query = match artist.as_str() {
    "" => format!("query=recording:\"{title}\""),
    _artist => format!("query=recording:\"{title}\" AND artist:\"{artist}\""),
  };
  let response = crate::album_art::curl(&[
    "--get",
    "--data-urlencode",
    &query,
    "--data-urlencode",
    "fmt=json",
    "--data-urlencode",
    "limit=20",
    "https://musicbrainz.org/ws/2/recording/",
  ])
  .run(processes)?;
  lookup_to_vec(search, response)
}

fn save_proposals(
  root: &Path,
  at: &Path,
  file: &FoundTrack,
  bytes: &[u8],
  files: &mut (impl FileSystem + Writer),
) -> io::Result<()> {
  let _metadata = lock(&root.join("music"), files)?;
  validate(file, files)?;

  console_core_atomic_writes::whole_with_folders(at, bytes)
    .run(files)
    .map_err(io::Error::other)
}

fn lookup_to_vec(search: &Search, response: Option<Vec<u8>>) -> io::Result<Vec<u8>> {
  let proposals: Vec<_> = match response {
    Some(bytes) => {
      let response_2: Response = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
      let Ok(found) = proposals(response_2, search);

      found
    }
    None => Vec::new(),
  };
  serde_json::to_vec(&proposals).map_err(io::Error::other)
}

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, Reader, Writer, open_lock_file};
use console_core_state_machine::portable::run_shared;

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::DurationArithmetic;

  #[test]
  fn a_following_lookup_waits_for_the_shared_rate_limit() -> Result<(), Box<dyn std::error::Error>>
  {
    use console_operating_system::wall_clock::{SystemWallClock, from_system_time};
    use console_operating_system_wall_clock::UnixTime;
    use console_waiting::clock::TestClock;
    use std::cell::Cell;

    struct Observations(Cell<Duration>);

    impl WallClock for Observations {
      fn now(&self) -> Result<UnixTime, Never> {
        let current = self.0.get();
        self
          .0
          .set(current.within_limits_add(Duration::from_secs(1)));

        Ok(UnixTime::SinceEpoch(current))
      }
    }

    let cache = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("musicbrainz-search-permits"),
    )?;
    let mut files = console_core_atomic_writes::LocalFiles;
    let mut waiting = TestClock::default();
    let first = request_slot(&cache, &SystemWallClock, &mut waiting, &mut files)?;
    drop(first);

    let stamp = filesystem::metadata(cache.join("musicbrainz-last-request")).run(&mut files)?;
    let modified = stamp.modified()?;
    let Ok(stamped) = from_system_time(modified);
    let Ok(observed) = stamped.since_epoch_or_zero();
    let clock = Observations(Cell::new(observed));
    let next = request_slot(&cache, &clock, &mut waiting, &mut files)?;
    drop(next);
    assert_eq!(waiting.paused, [Duration::from_millis(150)]);

    Ok(())
  }

  #[test]
  fn online_candidates_require_title_and_known_artist_to_match() {
    let Ok(song) = Song::of(Path::new("/music/Fixture Artist - Fixture Song.flac"));
    let Ok(search) = query(&song);
    let entry = |artist: &str, title: &str| Recording {
      title: title.to_owned(),
      score: 100,
      artist: vec![Credit {
        name: artist.to_owned(),
        joinphrase: String::new(),
      }],
      releases: vec![
        Release {
          title: "First Album".to_owned(),
        },
        Release {
          title: "Second Album".to_owned(),
        },
      ],
    };
    assert_eq!(
      candidate(entry("Other Artist", "Fixture Song"), &search),
      Ok(None)
    );
    assert_eq!(
      candidate(entry("Fixture Artist", "Other Song"), &search),
      Ok(None)
    );
    let Ok(selected) = candidate(entry("Fixture Artist", "Fixture Song"), &search);
    assert_eq!(selected.map(|tag| tag.album), Some(String::new()));
  }
}
