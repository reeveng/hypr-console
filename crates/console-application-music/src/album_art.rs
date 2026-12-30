//! Album covers are cached locally. Online lookup is an explicit user action.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_atomic_writes::{Effect, LocalFiles, Reader, Writer, filesystem};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_wall_clock::{UnixTime, WallClock, wall_time};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::SystemTime;

use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::Locations;
use console_core_state_machine::portable::run_shared;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use serde::{Deserialize, Serialize};

use crate::albums::{Album, Key, release_id};

const AGENT: &str = concat!(
  "Console-Music-Library/",
  env!("CARGO_PKG_VERSION"),
  " (Music Library desktop application)"
);
const MAX_ART: u32 = 8 * 1024 * 1024;
const RESPONSE_CODE_BYTES: u32 = 3;
const MAX_PROCESS_ERRORS: u64 = 64 * 1024;
const SIDE: u32 = 256;
const QUALITY: u8 = 58;
const COVER_NAMES: [&str; 4] = ["cover.jpg", "cover.png", "folder.jpg", "front.jpg"];

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "music-index decodes the argument with an explicit 128 KiB limit"
)]
pub struct Lookup {
  pub album: Key,
  pub artist: String,
  pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
  Saved,
  Unavailable,
}

fn location(key: &Key, places: &mut impl Locations) -> Result<Option<PathBuf>, Never> {
  let Ok(cache) = Base::Cache.ours().run(places);
  let bytes = match serde_json::to_vec(key) {
    Ok(bytes) => bytes,
    Err(fault) => {
      console_core_logging::warn!("could not encode the album identity: {fault}");

      return Ok(None);
    }
  };
  let hash = bytes
    .into_iter()
    .fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| {
      (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });

  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the filename is a locally formatted 16-digit hash with a fixed extension"
    )
  )]
  let destination = cache.map(|root| {
    root
      .join("music")
      .join("album-art-v2")
      .join(format!("{hash:016x}.jpg"))
  });

  Ok(destination)
}

#[must_use = "this effect does nothing until it is run"]
pub fn cached<Places: Locations, Files: Reader>(
  key: &Key,
) -> impl Effect<Option<PathBuf>, Never, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let Ok(candidate) = location(key, places);

    match candidate {
      Some(path) => {
        let Ok(found) = cached_cover(&path, files);

        Ok(found.map(|()| path))
      }
      None => Ok(None),
    }
  }
}

fn cached_cover(path: &Path, files: &mut impl Reader) -> Result<Option<()>, Never> {
  match console_core_atomic_writes::read_prefix(path, 0).run(files) {
    Ok(_) => Ok(Some(())),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => {
        console_core_logging::debug!("could not open cached cover {}: {fault}", path.display());

        Ok(None)
      }
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn forget<Places: Locations, Files: FileSystem>(
  key: &Key,
) -> impl Effect<(), io::Error, (Places, Files)> {
  move |(places, files): &mut (Places, Files)| {
    let Ok(candidate) = location(key, places);

    match candidate {
      Some(path) => crate::review::remove(&path).run(files),
      None => Ok(()),
    }
  }
}

#[derive(Clone, Copy)]
enum Artwork {
  Image,
  Unrecognized,
}

fn is_cover(bytes: &[u8]) -> Result<Artwork, Never> {
  Ok(match bytes {
    [0xff, 0xd8, 0xff, ..]
    | [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..]
    | [
      b'R',
      b'I',
      b'F',
      b'F',
      _,
      _,
      _,
      _,
      b'W',
      b'E',
      b'B',
      b'P',
      ..,
    ] => Artwork::Image,
    _ => Artwork::Unrecognized,
  })
}

fn save(
  destination: &Path,
  bytes: &[u8],
  files: &mut impl Writer,
  thumbnails: &mut impl CoverThumbnails,
) -> io::Result<Cover> {
  let Ok(valid) = is_cover(bytes);
  let Ok(size) = console_core_number_conversion::fitted::<_, u32>(bytes.len());

  match (valid, size <= MAX_ART) {
    (Artwork::Image, true) => store_thumbnail(destination, bytes, files, thumbnails),
    (Artwork::Unrecognized, _) | (_, false) => Ok(Cover::Unavailable),
  }
}

fn store_thumbnail(
  destination: &Path,
  bytes: &[u8],
  files: &mut impl Writer,
  thumbnails: &mut impl CoverThumbnails,
) -> io::Result<Cover> {
  let parent = destination
    .parent()
    .ok_or_else(|| io::Error::other("album artwork has no cache directory"))?;
  let image = thumbnails.thumbnail(parent, bytes)?;
  let thumbnail = match image {
    Some(image_2) => image_2,
    None => return Ok(Cover::Unavailable),
  };
  console_core_atomic_writes::whole_with_folders(destination, &thumbnail)
    .run(files)
    .map_err(io::Error::other)?;

  Ok(Cover::Saved)
}

pub trait CoverThumbnails {
  fn thumbnail(&mut self, cache: &Path, bytes: &[u8]) -> io::Result<Option<Vec<u8>>>;
}

pub struct LocalCoverThumbnails;

impl CoverThumbnails for LocalCoverThumbnails {
  fn thumbnail(&mut self, cache: &Path, bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
    thumbnail(cache, bytes)
  }
}

fn thumbnail(cache: &Path, bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    cache,
  ))?;
  let at = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private_under(cache, "cover"),
  )
  .map_err(io::Error::other)?;
  let Ok(staged) = TemporaryPath::directory(at, |_, fault| {
    console_core_logging::debug!("removing cover staging directory: {fault}")
  });
  let result = staged_thumbnail(&staged, bytes);
  let Ok(()) = LocalFiles::run(staged.cleanup());

  result
}

fn staged_thumbnail(staged: &Path, bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
  let path = staged.join("image");
  LocalFiles::run(console_core_atomic_writes::whole(&path, bytes)).map_err(io::Error::other)?;
  let size = console_pictures::LocalPictureSources::run(console_pictures::measure(&path))
    .map_err(io::Error::other)?;

  match size.reject(|size_2| size_2.width.max(size_2.height) > 8192) {
    Some(console_core_geometry::Size { .. }) => {}
    None => return Ok(None),
  }

  staged_thumbnail_with_path(&path)
}

fn staged_thumbnail_with_path(path: &PathBuf) -> io::Result<Option<Vec<u8>>> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let decoded = console_pictures::LocalPictureSources::run(console_pictures::decoded(
    cores,
    path,
    console_core_geometry::Size {
      width: SIDE,
      height: SIDE,
    },
  ))
  .map_err(io::Error::other)?;
  let pixels = match decoded {
    Some(pixels) => pixels,
    None => return Ok(None),
  };
  let Ok(size_3) = pixels.size();
  let Ok(quality) =
    console_core_joint_photographic_experts_group_files::Quality::percent(QUALITY);
  let jpeg = console_core_joint_photographic_experts_group_files::encoded(
    &console_core_joint_photographic_experts_group_files::Picture {
      size: size_3,
      bytes: pixels.bytes,
    },
    quality,
  )
  .map_err(io::Error::other)?;

  Ok(Some(jpeg))
}

#[must_use = "this effect does nothing until it is run"]
pub fn local<
  Places: Locations,
  Files: FileSystem + Reader + Writer,
  Thumbnails: CoverThumbnails,
>(
  albums: &[Album<'_>],
) -> impl Effect<(), Never, (Places, Files, Thumbnails)> {
  move |services: &mut (Places, Files, Thumbnails)| local_covers(albums, services)
}

fn local_covers(
  albums: &[Album<'_>],
  services: &mut (
    impl Locations,
    impl FileSystem + Reader + Writer,
    impl CoverThumbnails,
  ),
) -> Result<(), Never> {
  let mut folders = BTreeMap::new();

  for album in albums {
    for parent in album.tracks.iter().flat_map(|song| song.path.parent()) {
      let owner = folders.entry(parent).or_insert(Some(&album.key));

      match (*owner).reject(|key| *key != &album.key) {
        Some(Key::Release(_) | Key::Named { .. }) => {}
        None => *owner = None,
      }
    }
  }

  for album in albums {
    let Ok(()) = local_album(album, &folders, services);
  }

  Ok(())
}

fn local_album(
  album: &Album<'_>,
  folders: &BTreeMap<&Path, Option<&Key>>,
  (places, files, thumbnails): &mut (
    impl Locations,
    impl FileSystem + Reader + Writer,
    impl CoverThumbnails,
  ),
) -> Result<(), Never> {
  let Ok(target) = missing_cover(&album.key, places, files);
  let destination = match target {
    Some(destination) => destination,
    None => return Ok(()),
  };
  let Ok(cover) = local_image(album, folders, files);

  match cover {
    Some(bytes) => {
      let Ok(()) = save_local(&destination, &bytes, files, thumbnails);
    }
    None => {}
  }

  Ok(())
}

fn save_local(
  path: &Path,
  bytes: &[u8],
  files: &mut impl Writer,
  thumbnails: &mut impl CoverThumbnails,
) -> Result<(), Never> {
  match save(path, bytes, files, thumbnails) {
    Ok(Cover::Saved | Cover::Unavailable) => {}
    Err(fault) => console_core_logging::warn!("could not save local cover: {fault}"),
  }

  Ok(())
}

fn missing_cover(
  key: &Key,
  places: &mut impl Locations,
  files: &mut impl Reader,
) -> Result<Option<PathBuf>, Never> {
  let Ok(path) = location(key, places);

  match path {
    Some(destination) => match cached_cover(&destination, files) {
      Ok(Some(())) => Ok(None),
      Ok(None) => Ok(Some(destination)),
    },
    None => Ok(None),
  }
}

fn local_image(
  album: &Album<'_>,
  folders: &BTreeMap<&Path, Option<&Key>>,
  files: &mut (impl FileSystem + Reader),
) -> Result<Option<Vec<u8>>, Never> {
  for song in &album.tracks {
    let Ok(found) = console_music_playback::art::picture(&song.path).run(files);

    match found {
      Some(picture) => return Ok(Some(picture)),
      None => continue,
    }
  }

  folder_image(album, folders, files)
}

fn folder_image(
  album: &Album<'_>,
  folders: &BTreeMap<&Path, Option<&Key>>,
  files: &mut impl Reader,
) -> Result<Option<Vec<u8>>, Never> {
  let album_folders = album
    .tracks
    .iter()
    .flat_map(|song| song.path.parent())
    .reject(|parent| folders.get(parent).copied() != Some(Some(&album.key)));

  for parent in album_folders {
    let Ok(found) = sidecar(parent, files);

    match found {
      Some(picture) => return Ok(Some(picture)),
      None => continue,
    }
  }

  Ok(None)
}

fn sidecar(parent: &Path, files: &mut impl Reader) -> Result<Option<Vec<u8>>, Never> {
  for name in COVER_NAMES {
    #[cfg_attr(
      dylint_lib = "explicit086_no_climbing_join",
      expect(
        explicit086_no_climbing_join,
        reason = "COVER_NAMES holds four literal file basenames"
      )
    )]
    let candidate = parent.join(name);
    let Ok(found) = read_sidecar(&candidate, files);

    match found {
      Some(bytes) => return Ok(Some(bytes)),
      None => {}
    }
  }

  Ok(None)
}

fn read_sidecar(candidate: &Path, files: &mut impl Reader) -> Result<Option<Vec<u8>>, Never> {
  let bytes =
    match console_core_atomic_writes::read_prefix(candidate, MAX_ART.within_limits_add(1))
      .run(files)
    {
      Ok(bytes) => bytes,
      Err(fault) => {
        match fault.kind().cmp(&io::ErrorKind::NotFound) {
          Ordering::Equal => {}
          Ordering::Less | Ordering::Greater => {
            console_core_logging::debug!("could not read cover {}: {fault}", candidate.display())
          }
        }

        return Ok(None);
      }
    };

  recognized_cover(bytes)
}

fn recognized_cover(bytes: Vec<u8>) -> Result<Option<Vec<u8>>, Never> {
  let Ok(valid) = is_cover(&bytes);

  Ok(match valid {
    Artwork::Image => Some(bytes),
    Artwork::Unrecognized => None,
  })
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz includes response metadata outside the fields used here, and curl bounds the response body"
)]
struct Search {
  #[serde(rename = "release-groups")]
  groups: Vec<Group>,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "MusicBrainz adds unrelated release-group fields, and curl bounds the response body"
)]
struct Group {
  id: String,
  title: String,
  #[serde(rename = "artist-credit")]
  credit: Vec<Credit>,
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

fn normalized(said: &str) -> Result<String, Never> {
  Ok(
    said
      .split_whitespace()
      .collect::<Vec<_>>()
      .join(" ")
      .to_lowercase(),
  )
}

struct NamedRelease<'a> {
  artist: &'a str,
  title: &'a str,
}

fn match_group(search: Search, wanted: NamedRelease<'_>) -> Result<Option<String>, Never> {
  let mut matches = search.groups.into_iter().flat_map(|group| {
    let author: String = group
      .credit
      .into_iter()
      .flat_map(|credit| [credit.name, credit.joinphrase])
      .collect();
    let Ok(id) = release_id(&group.id);
    let Ok(artist) = normalized(&author);
    let Ok(title) = normalized(&group.title);

    match (
      id,
      (artist.as_str(), title.as_str()) == (wanted.artist, wanted.title),
    ) {
      (Some(_valid), true) => Some(group.id),
      (None, _) | (_, false) => None,
    }
  });

  Ok(match (matches.next(), matches.next()) {
    (Some(id), None) => Some(id),
    _ambiguous_or_missing => None,
  })
}

pub(crate) enum RequestSlot {
  Granted(std::fs::File),
  Busy,
  CoolingDown,
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn requests<Dependency: FileSystem + Writer>(
  cache: &Path,
  observed: UnixTime,
) -> impl Effect<RequestSlot, io::Error, Dependency> {
  move |files: &mut Dependency| request_slot(cache, observed, files)
}

fn request_slot(
  cache: &Path,
  observed: UnixTime,
  files: &mut (impl FileSystem + Writer),
) -> io::Result<RequestSlot> {
  filesystem::create_folders(cache).run(files)?;
  let lock =
    console_core_atomic_writes::open_lock_file(&cache.join("musicbrainz-rate")).run(files)?;

  claim_slot(lock, cache, observed, files)
}

fn claim_slot(
  lock: std::fs::File,
  cache: &Path,
  observed: UnixTime,
  files: &mut (impl FileSystem + Writer),
) -> io::Result<RequestSlot> {
  use std::fs::TryLockError;

  match run_shared(filesystem::try_lock(), &lock) {
    Ok(()) => {}
    Err(TryLockError::WouldBlock) => return Ok(RequestSlot::Busy),
    Err(TryLockError::Error(fault)) => return Err(fault),
  }

  reserve_slot(lock, cache, observed, files)
}

fn reserve_slot(
  lock: std::fs::File,
  cache: &Path,
  observed: UnixTime,
  files: &mut (impl FileSystem + Writer),
) -> io::Result<RequestSlot> {
  let stamp = cache.join("musicbrainz-last-request");
  let previous = last_request(&lock, &stamp, files)?;

  let Ok(age) = request_age(previous, observed);

  match age {
    Some(Ordering::Less) => return Ok(RequestSlot::CoolingDown),
    Some(Ordering::Equal | Ordering::Greater) | None => {}
  }

  console_core_atomic_writes::publish(&stamp, b"1")
    .run(files)
    .map_err(io::Error::other)?;

  Ok(RequestSlot::Granted(lock))
}

fn request_age(
  previous: Option<SystemTime>,
  observed: UnixTime,
) -> Result<Option<Ordering>, Never> {
  let elapsed = previous.and_then(|last| {
    let Ok(then) = console_operating_system::wall_clock::from_system_time(last);
    let Ok(age) = observed.elapsed_since(then);

    age
  });

  Ok(elapsed.map(|age| age.cmp(&Duration::from_secs(1))))
}

fn last_request(
  lock: &std::fs::File,
  stamp: &Path,
  files: &mut impl FileSystem,
) -> io::Result<Option<SystemTime>> {
  let legacy_time = last_request_legacy_time(lock)?;
  let stamp_time = stamp_modified(stamp, files)?;

  Ok(legacy_time.max(stamp_time))
}

fn stamp_modified(stamp: &Path, files: &mut impl FileSystem) -> io::Result<Option<SystemTime>> {
  Ok(match filesystem::metadata(stamp).run(files) {
    Ok(info) => {
      let modified = info.modified()?;

      Some(modified)
    }
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => None,
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  })
}

fn last_request_legacy_time(lock: &std::fs::File) -> io::Result<Option<SystemTime>> {
  let legacy = console_core_atomic_writes::run_shared(
    console_core_atomic_writes::filesystem::file_metadata(),
    lock,
  )?;
  Ok(match legacy.len() {
    0 => None,
    _ => {
      let modified = legacy.modified()?;

      Some(modified)
    }
  })
}

pub trait ArtworkProcesses {
  fn capture(&mut self, command: &mut Command, budget: CaptureBudget) -> io::Result<Output>;
}

pub struct LocalArtworkProcesses;

impl ArtworkProcesses for LocalArtworkProcesses {
  fn capture(&mut self, command: &mut Command, budget: CaptureBudget) -> io::Result<Output> {
    capture_command(budget).run(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn curl<Processes: ArtworkProcesses>(
  arguments: &[&str],
) -> impl Effect<Option<Vec<u8>>, io::Error, Processes> {
  move |processes: &mut Processes| download(arguments, processes)
}

fn download(
  arguments: &[&str],
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<Vec<u8>>> {
  let budget = CaptureBudget {
    time: Duration::from_secs(22),
    stdout_bytes: u64::from(MAX_ART).within_limits_add(u64::from(RESPONSE_CODE_BYTES)),
    stderr_bytes: MAX_PROCESS_ERRORS,
  };
  let Ok(mut command) = Program::Curl.command();
  command
    .args([
      "--disable",
      "--silent",
      "--show-error",
      "--fail",
      "--location",
      "--max-time",
      "20",
      "--max-filesize",
      "8388608",
      "--proto",
      "=https",
      "--proto-redir",
      "=https",
      "--user-agent",
      AGENT,
      "--write-out",
      "%{response_code}",
    ])
    .args(arguments)
    .stdin(Stdio::null());
  let reply = processes.capture(&mut command, budget)?;

  let Ok(response_code_size) = console_core_number_conversion::index(RESPONSE_CODE_BYTES);
  let (body, code) = reply
    .stdout
    .split_at_checked(
      reply
        .stdout
        .len()
        .within_limits_subtract(response_code_size),
    )
    .ok_or_else(|| io::Error::other("album artwork request returned an invalid response"))?;
  let Ok(body_bytes) = console_core_number_conversion::fixed_index(body.len());

  match body_bytes.cmp(&u64::from(MAX_ART)) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => {
      return Err(io::Error::other(
        "album artwork response exceeded its size limit",
      ));
    }
  }

  download_with_code(&reply, body, code)
}

fn download_with_code(reply: &Output, body: &[u8], code: &[u8]) -> io::Result<Option<Vec<u8>>> {
  match (reply.status.success(), code) {
    (true, b"200") => Ok(Some(body.to_vec())),
    (_, b"404") => Ok(None),
    _ => Err(io::Error::other(format!(
      "album artwork request ended with {}",
      reply.status
    ))),
  }
}

fn route(
  key: &Key,
  cache: &Path,
  clock: &impl WallClock,
  files: &mut (impl FileSystem + Writer),
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<String>> {
  match key {
    Key::Release(id) => {
      let Ok(valid) = release_id(id);
      Ok(valid.map(|release| format!("https://coverartarchive.org/release/{release}/")))
    }
    Key::Named { artist, title } => {
      let wanted = NamedRelease { artist, title };
      let group = release_group(wanted, cache, clock, files, processes)?;
      Ok(group.map(|id| format!("https://coverartarchive.org/release-group/{id}/")))
    }
  }
}

fn release_group(
  wanted: NamedRelease<'_>,
  cache: &Path,
  clock: &impl WallClock,
  files: &mut (impl FileSystem + Writer),
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<String>> {
  match wanted.artist {
    "" => return Ok(None),
    _artist => {}
  }

  let Ok(observed) = run_shared(wall_time(), clock);
  let slot = requests(cache, observed).run(files)?;

  let _guard = match slot {
    RequestSlot::Granted(lock) => lock,
    RequestSlot::Busy | RequestSlot::CoolingDown => {
      return Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "MusicBrainz is busy, try again in a moment",
      ));
    }
  };
  search_group(wanted, processes)
}

fn search_group(
  wanted: NamedRelease<'_>,
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<String>> {
  let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
  let query = format!(
    "query=releasegroup:\"{}\" AND artist:\"{}\"",
    quoted(wanted.title),
    quoted(wanted.artist)
  );
  let bytes = curl(&[
    "--get",
    "--data-urlencode",
    &query,
    "--data-urlencode",
    "fmt=json",
    "--data-urlencode",
    "limit=25",
    "https://musicbrainz.org/ws/2/release-group/",
  ])
  .run(processes)?;
  let search = match bytes {
    Some(bytes_2) => serde_json::from_slice(&bytes_2).map_err(io::Error::other)?,
    None => return Ok(None),
  };
  let Ok(group) = match_group(search, wanted);

  Ok(group)
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "Cover Art Archive includes release metadata outside the image list, and curl bounds the response body"
)]
struct Archive {
  images: Vec<Image>,
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "Cover Art Archive includes image metadata outside these fields, and curl bounds the response body"
)]
struct Image {
  front: ImageSide,
  approved: Approval,
  image: String,
  #[serde(default)]
  thumbnails: BTreeMap<String, String>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(from = "bool")]
enum ImageSide {
  Front,
  Other,
}

impl From<bool> for ImageSide {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Front,
      false => Self::Other,
    }
  }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(from = "bool")]
enum Approval {
  Approved,
  Unapproved,
}

impl From<bool> for Approval {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Approved,
      false => Self::Unapproved,
    }
  }
}

fn archive_cover(bytes: &[u8]) -> io::Result<Option<String>> {
  let archive: Archive = serde_json::from_slice(bytes).map_err(io::Error::other)?;
  let front = archive.images.iter().find(|image| {
    matches!(
      (&image.front, &image.approved),
      (ImageSide::Front, Approval::Approved)
    )
  });
  let name = match front {
    Some(image) => match image
      .thumbnails
      .get("250")
      .or_else(|| image.thumbnails.get("small"))
    {
      Some(thumbnail) => thumbnail,
      None => &image.image,
    },
    None => return Ok(None),
  };
  let site = name
    .strip_prefix("http://")
    .or_else(|| name.strip_prefix("https://"));
  let Ok(url) = archive_cover_url(site);

  Ok(url.map(|url_2| format!("https://{url}", url = url_2)))
}

fn archive_cover_url(site: Option<&str>) -> core::result::Result<Option<&str>, Never> {
  Ok(match site.and_then(|site_2| site_2.split_once('/')) {
    Some(("coverartarchive.org" | "archive.org", _)) => site,
    Some((host, _)) => site.reject(|_| !host.ends_with(".archive.org")),
    None => None,
  })
}

fn official_cover(
  key: &Key,
  cache: &Path,
  clock: &impl WallClock,
  files: &mut (impl FileSystem + Writer),
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<Vec<u8>>> {
  let route = route(key, cache, clock, files, processes)?;
  let route_3 = match route {
    Some(route_2) => route_2,
    None => return Ok(None),
  };
  archive_image(&route_3, processes)
}

fn archive_image(
  route: &str,
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<Vec<u8>>> {
  let listing = curl(&[route]).run(processes)?;
  let url = listing.as_deref().map(archive_cover).transpose()?;

  match url.flatten() {
    Some(url_2) => curl(&[&url_2]).run(processes),
    None => Ok(None),
  }
}

#[derive(Deserialize)]
#[allow(
  unknown_lints,
  reason = "Explicit Rust checks this type before cfg_attr is expanded"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "yt-dlp returns extra video metadata, and fallback_cover bounds the reply before decoding"
)]
struct Video {
  id: String,
  title: String,
  channel: Option<String>,
  uploader: Option<String>,
}

fn matches_album(video: &Video, lookup: &Lookup) -> Result<Option<()>, Never> {
  let Ok(artist) = normalized(&lookup.artist);
  let Ok(album) = normalized(&lookup.title);
  let Ok(credit_3) = matches_album_credit(video);
  let topic = format!("{artist} - topic");
  let Ok(title) = normalized(&video.title);
  let trimmed = title
    .strip_suffix(" (full album)")
    .or_else(|| title.strip_suffix(" [full album]"));
  let title_2 = match trimmed {
    Some(trimmed_2) => trimmed_2,
    None => title.as_str(),
  };
  let expected = [format!("{artist} - {album}"), format!("{artist} – {album}")];

  let credited = [artist.as_str(), topic.as_str()].contains(&credit_3.as_str());

  Ok(credited.then_some(()).and_then(|()| {
    std::iter::once(&album)
      .chain(expected.iter())
      .any(|name| title_2 == name)
      .then_some(())
  }))
}

fn matches_album_credit(video: &Video) -> Result<String, Never> {
  let credit = video
    .channel
    .as_deref()
    .or(video.uploader.as_deref())
    .map(normalized);
  Ok(match credit {
    Some(Ok(credit_2)) => credit_2,
    None => String::new(),
  })
}

fn fallback_cover(
  lookup: &Lookup,
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<Vec<u8>>> {
  match (lookup.artist.trim(), lookup.title.trim()) {
    ("", _) | (_, "") => return Ok(None),
    (_artist, _title) => {}
  }

  let video = search_video(lookup, processes)?;

  match video {
    Some(video_2) => curl(&[&format!(
      "https://i.ytimg.com/vi/{}/hqdefault.jpg",
      video_2.id
    )])
    .run(processes),
    None => Ok(None),
  }
}

fn search_video(
  lookup: &Lookup,
  processes: &mut impl ArtworkProcesses,
) -> io::Result<Option<Video>> {
  let search = format!("ytsearch5:{} {} album", lookup.artist, lookup.title);
  let budget = CaptureBudget {
    time: Duration::from_secs(45),
    stdout_bytes: u64::from(MAX_ART),
    stderr_bytes: MAX_PROCESS_ERRORS,
  };
  let Ok(mut program) = Program::YtDlp.command();
  program
    .args([
      "--ignore-config",
      "--no-cache-dir",
      "--socket-timeout",
      "8",
      "--retries",
      "0",
      "--extractor-retries",
      "0",
      "--simulate",
      "--flat-playlist",
      "--dump-json",
      "--",
    ])
    .arg(search)
    .stdin(Stdio::null());
  let output = processes.capture(&mut program, budget)?;

  fallback_cover_code(&output)?;

  let Ok(video) = fallback_cover_video(lookup, &output);

  Ok(video)
}

fn fallback_cover_code(output: &Output) -> io::Result<()> {
  match output.status.code() {
    Some(0) => {}
    Some(_) | None => return Err(io::Error::other("YouTube artwork search failed")),
  }

  let Ok(output_bytes) = console_core_number_conversion::fixed_index(output.stdout.len());

  match output_bytes.cmp(&u64::from(MAX_ART)) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => {
      return Err(io::Error::other(
        "artwork search response exceeded its size limit",
      ));
    }
  }

  Ok(())
}

fn fallback_cover_video(
  lookup: &Lookup,
  output: &Output,
) -> core::result::Result<Option<Video>, Never> {
  Ok(
    output
      .stdout
      .split(|byte| *byte == b'\n')
      .reject(|line| line.is_empty())
      .flat_map(|line| match serde_json::from_slice::<Video>(line) {
        Ok(video) => Some(video),
        Err(fault) => {
          console_core_logging::debug!("could not decode an artwork search reply: {fault}");

          None
        }
      })
      .find(|video| {
        let Ok(matched) = matches_album(video, lookup);
        let Ok(length) = console_core_number_conversion::fixed_index(video.id.len());

        match (matched, length) {
          (Some(()), 11) => video
            .id
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_')),
          _ => false,
        }
      }),
  )
}

enum FetchState {
  CheckingArchive,
  SavingArchive,
  CheckingFallback,
  SavingFallback,
  Finished(io::Result<Cover>),
}

enum FetchEffect {
  FindArchive,
  FindFallback,
  Save(Vec<u8>),
}

impl EffectDependencies for FetchEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::FindArchive => &[
        Service::FileSystem,
        Service::Network,
        Service::Process,
        Service::Clock,
      ],
      Self::FindFallback => &[Service::Network, Service::Process, Service::Clock],
      Self::Save(_) => &[Service::FileSystem],
    })
  }
}

enum FetchReply {
  Archive(Option<Vec<u8>>),
  Fallback(io::Result<Option<Vec<u8>>>),
  Saved(io::Result<Cover>),
}

struct Fetch;

type FetchTurn = SingleTransition<FetchState, FetchEffect>;

#[doc = "Reject unknown services."]
#[doc = "Owner = Album artwork lookup"]
#[doc = "Lifetime = 1 cover lookup"]
#[doc = "Cost = 1 archive search, one fallback and at most two saves"]
#[doc = "Failure = Archive misses fall back to a second source. A failed write ends the lookup."]
#[doc = "Recovery = A subsequent lookup can retry an unavailable image."]
#[doc = "Late events = Only process a reply in its expected phase, with one synchronous effect outstanding."]
#[doc = "Authorize Initialize by artwork worker -> FindArchive"]
#[doc = "Authorize Archive by archive client -> Save, FindFallback"]
#[doc = "Authorize Fallback by fallback client -> Save"]
#[doc = "Authorize Saved by thumbnail cache -> FindFallback"]
impl SingleEffectMachine for Fetch {
  type Input = ();
  type State = FetchState;
  type Request = FetchReply;
  type Effect = FetchEffect;

  fn initialize(_input: &(), _previous: Option<FetchState>) -> Result<FetchTurn, Never> {
    Ok(FetchTurn {
      state: FetchState::CheckingArchive,
      effect: Some(FetchEffect::FindArchive),
    })
  }

  fn handle(state: FetchState, request: FetchReply) -> Result<FetchTurn, Never> {
    let (next, effect) = match (state, request) {
      (FetchState::CheckingArchive, FetchReply::Archive(Some(bytes))) => {
        (FetchState::SavingArchive, Some(FetchEffect::Save(bytes)))
      }
      (FetchState::CheckingArchive, FetchReply::Archive(None))
      | (FetchState::SavingArchive, FetchReply::Saved(Ok(Cover::Unavailable))) => (
        FetchState::CheckingFallback,
        Some(FetchEffect::FindFallback),
      ),
      (FetchState::CheckingFallback, FetchReply::Fallback(result)) => {
        return Self::fallback(result);
      }
      (FetchState::SavingArchive, FetchReply::Saved(result))
      | (FetchState::SavingFallback, FetchReply::Saved(result)) => {
        (FetchState::Finished(result), None)
      }
      (unchanged, _) => (unchanged, None),
    };

    Ok(FetchTurn {
      state: next,
      effect,
    })
  }
}

impl Fetch {
  fn fallback(result: io::Result<Option<Vec<u8>>>) -> Result<FetchTurn, Never> {
    Ok(match result {
      Ok(Some(bytes)) => FetchTurn {
        state: FetchState::SavingFallback,
        effect: Some(FetchEffect::Save(bytes)),
      },
      Ok(None) => FetchTurn {
        state: FetchState::Finished(Ok(Cover::Unavailable)),
        effect: None,
      },
      Err(fault) => FetchTurn {
        state: FetchState::Finished(Err(fault)),
        effect: None,
      },
    })
  }
}

pub struct LookupServices<Places, Files, Processes, Wall, Thumbnails> {
  pub places: Places,
  pub files: Files,
  pub processes: Processes,
  pub wall_clock: Wall,
  pub thumbnails: Thumbnails,
}

#[must_use = "this effect does nothing until it is run"]
pub fn fetch<
  Places: Locations,
  Files: FileSystem + Writer,
  Processes: ArtworkProcesses,
  Wall: WallClock,
  Thumbnails: CoverThumbnails,
>(
  lookup: &Lookup,
) -> impl Effect<Cover, io::Error, LookupServices<Places, Files, Processes, Wall, Thumbnails>> {
  move |services: &mut LookupServices<Places, Files, Processes, Wall, Thumbnails>| {
    fetch_cover(lookup, services)
  }
}

fn fetch_cover(
  lookup: &Lookup,
  services: &mut LookupServices<
    impl Locations,
    impl FileSystem + Writer,
    impl ArtworkProcesses,
    impl WallClock,
    impl CoverThumbnails,
  >,
) -> io::Result<Cover> {
  let Ok(destination) = location(&lookup.album, &mut services.places);
  let destination_2 =
    destination.ok_or_else(|| io::Error::other("album art cache is unavailable"))?;
  let cache = destination_2
    .parent()
    .ok_or_else(|| io::Error::other("album art cache has no parent"))?;

  let Ok(start) = Fetch::initialize(&(), None);
  let settled = Fetch::run_effects(start, 4, services, |dependencies, step| {
    let Ok(reply) = carry_fetch(lookup, cache, &destination_2, dependencies, step);

    reply
  });

  fetch_cover_with_settled(settled)
}

fn carry_fetch(
  lookup: &Lookup,
  cache: &Path,
  destination: &Path,
  dependencies: &mut LookupServices<
    impl Locations,
    impl FileSystem + Writer,
    impl ArtworkProcesses,
    impl WallClock,
    impl CoverThumbnails,
  >,
  step: FetchEffect,
) -> Result<FetchReply, Never> {
  Ok(match step {
    FetchEffect::FindArchive => {
      let bytes = match official_cover(
        &lookup.album,
        cache,
        &dependencies.wall_clock,
        &mut dependencies.files,
        &mut dependencies.processes,
      ) {
        Ok(bytes) => bytes,
        Err(fault) => {
          console_core_logging::debug!("could not get Cover Art Archive artwork: {fault}");

          None
        }
      };

      FetchReply::Archive(bytes)
    }
    FetchEffect::FindFallback => {
      FetchReply::Fallback(fallback_cover(lookup, &mut dependencies.processes))
    }
    FetchEffect::Save(bytes) => FetchReply::Saved(save(
      destination,
      &bytes,
      &mut dependencies.files,
      &mut dependencies.thumbnails,
    )),
  })
}

fn fetch_cover_with_settled(
  settled: core::result::Result<FetchState, SingleTransition<FetchState, FetchEffect>>,
) -> io::Result<Cover> {
  match settled {
    Ok(FetchState::Finished(result)) => result,
    Ok(
      FetchState::CheckingArchive
      | FetchState::SavingArchive
      | FetchState::CheckingFallback
      | FetchState::SavingFallback,
    )
    | Err(_) => Err(io::Error::other("album artwork lookup did not finish")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn unusable_archive_art_falls_back_and_saves_the_second_image() {
    let Ok(start) = Fetch::initialize(&(), None);
    let mut attempted = Vec::new();
    let result = Fetch::run_effects(start, 4, &mut attempted, |attempts, effect| match effect {
      FetchEffect::FindArchive => FetchReply::Archive(Some(vec![1])),
      FetchEffect::FindFallback => FetchReply::Fallback(Ok(Some(vec![2]))),
      FetchEffect::Save(bytes) => {
        let outcome = match bytes.as_slice() {
          [2] => Cover::Saved,
          _ => Cover::Unavailable,
        };
        attempts.push(bytes);

        FetchReply::Saved(Ok(outcome))
      }
    });

    assert_eq!(attempted, [vec![1], vec![2]]);
    assert!(matches!(result, Ok(FetchState::Finished(Ok(Cover::Saved)))));
  }

  #[test]
  fn saving_failure_is_returned_before_fallback() {
    let Ok(start) = Fetch::initialize(&(), None);
    let mut fallback = Vec::new();
    let result = Fetch::run_effects(start, 4, &mut fallback, |attempts, effect| match effect {
      FetchEffect::FindArchive => FetchReply::Archive(Some(vec![1])),
      FetchEffect::FindFallback => {
        attempts.push(());

        FetchReply::Fallback(Ok(None))
      }
      FetchEffect::Save(_) => {
        FetchReply::Saved(Err(io::Error::from(io::ErrorKind::PermissionDenied)))
      }
    });

    assert!(fallback.is_empty());
    assert!(
      matches!(result, Ok(FetchState::Finished(Err(fault))) if fault.kind() == io::ErrorKind::PermissionDenied)
    );
  }

  #[test]
  fn video_art_requires_release_and_channel_to_agree() {
    let lookup = Lookup {
      album: Key::Named {
        artist: "fixture artist".to_owned(),
        title: "fixture album".to_owned(),
      },
      artist: "Fixture Artist".to_owned(),
      title: "Fixture Album".to_owned(),
    };
    let mut video = Video {
      id: "public-test".to_owned(),
      title: "Fixture Artist - Fixture Album (Full Album)".to_owned(),
      channel: Some("Fixture Artist - Topic".to_owned()),
      uploader: None,
    };
    assert_eq!(matches_album(&video, &lookup), Ok(Some(())));
    video.channel = Some("Unrelated music channel".to_owned());
    assert_eq!(matches_album(&video, &lookup), Ok(None));
    video.channel = Some("Fixture Artist".to_owned());
    video.title = "Different Album".to_owned();
    assert_eq!(matches_album(&video, &lookup), Ok(None));
  }
}
