//! Bounded file loading and a single decoded canvas for all outputs.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use console_core_filesystem_contract::{
  Effect, LinkResolution, NonblockingFiles, open_nonblocking_read,
};
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_webp_files::{Animation, Picture, Playback, measured};
use console_wallpaper_client::Motion;

use crate::play::{Activation, Timing};

const MOST_FILE_BYTES: u32 = 64 * 1024 * 1024;
const MOST_PIXELS: u64 = 8 * 1024 * 1024;
const MOST_SIDE: u32 = 8192;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileVersion {
  device: u64,
  inode: u64,
  bytes: u64,
  updated: (i64, i64),
  changed: (i64, i64),
}

enum VersionMatch {
  Same,
  Different,
}

impl From<bool> for VersionMatch {
  fn from(matches: bool) -> Self {
    match matches {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

impl FileVersion {
  fn read(metadata: &Metadata) -> Result<Self, Never> {
    Ok(Self {
      device: metadata.dev(),
      inode: metadata.ino(),
      bytes: metadata.len(),
      updated: (metadata.mtime(), metadata.mtime_nsec()),
      changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
  }
}

enum Content {
  Still,
  Animated {
    asset: Animation,
    delay: Option<Duration>,
  },
}

struct Named {
  at: PathBuf,
  version: FileVersion,
  motion: Motion,
  content: Content,
}

impl Named {
  fn timing(&self) -> Result<Timing, Never> {
    Ok(match (&self.content, self.motion) {
      (
        Content::Animated {
          delay: Some(delay), ..
        },
        Motion::Play,
      ) => Timing::Moving(*delay),
      (Content::Still, _)
      | (Content::Animated { delay: None, .. }, _)
      | (Content::Animated { delay: Some(_), .. }, Motion::Freeze) => Timing::Still,
    })
  }
}

pub struct Drawing {
  ground: [u8; 3],
  color: [u8; 3],
  named: Option<Named>,
  pub size: Size<u32>,
  pub bytes: Vec<u8>,
  pub revision: u64,
  pub content: u64,
}

pub struct Decode {
  at: PathBuf,
  motion: Motion,
  ground: [u8; 3],
  shown: Option<FileVersion>,
}

pub struct Ready {
  named: Named,
  size: Size<u32>,
  bytes: Vec<u8>,
}

pub enum Prepared {
  Reuse(Motion),
  Ready(Box<Ready>),
}

impl Drawing {
  pub fn new(ground: [u8; 3]) -> Result<Self, Never> {
    let [red, green, blue] = ground;
    Ok(Self {
      ground,
      color: ground,
      named: None,
      size: Size {
        width: 1,
        height: 1,
      },
      bytes: vec![blue, green, red, 255],
      revision: 1,
      content: 1,
    })
  }

  pub fn clear(&mut self, color: [u8; 3]) -> Result<(), Never> {
    let [red, green, blue] = color;
    self.color = color;
    self.named = None;
    self.size = Size {
      width: 1,
      height: 1,
    };
    self.bytes = vec![blue, green, red, 255];
    self.revision = self.revision.wrapping_add(1);
    self.content = self.content.wrapping_add(1);
    Ok(())
  }

  pub fn decoding(&self, at: PathBuf, motion: Motion) -> Result<Decode, Never> {
    let shown = self
      .named
      .as_ref()
      .reject(|named| named.at != at)
      .map(|named| named.version);

    Ok(Decode {
      at,
      motion,
      ground: self.ground,
      shown,
    })
  }

  pub fn install(&mut self, prepared: Prepared) -> Result<Activation, Never> {
    match prepared {
      Prepared::Reuse(motion) => match self.named.as_mut() {
        Some(named) => change_motion(named, motion),
        None => Ok(Activation::Unchanged),
      },
      Prepared::Ready(ready) => {
        let Ok(timing) = ready.named.timing();
        self.size = ready.size;
        self.bytes = ready.bytes;
        self.named = Some(ready.named);
        self.revision = self.revision.wrapping_add(1);
        self.content = self.content.wrapping_add(1);

        Ok(Activation::Modified(timing))
      }
    }
  }

  pub fn advance(&mut self) -> Result<Timing, Never> {
    let (asset, delay, at) = match self.named.as_mut() {
      Some(Named {
        content: Content::Animated { asset, delay },
        at,
        ..
      }) => (asset, delay, at),
      Some(Named {
        content: Content::Still,
        ..
      })
      | None => return Ok(Timing::Still),
    };

    Ok(match asset.advance() {
      Ok(Some(long)) => {
        let Ok(picture) = asset.canvas();

        let Ok(()) = update_pixels(picture, &mut self.bytes);
        self.revision = self.revision.wrapping_add(1);
        *delay = Some(long);
        Timing::Moving(long)
      }
      Ok(None) => {
        *delay = None;
        Timing::Still
      }
      Err(fault) => {
        console_core_logging::warn!(
          "wallpaper {} stopped at its last good frame: {fault}",
          at.display()
        );
        *delay = None;
        Timing::Still
      }
    })
  }

  pub fn describing(&self) -> Result<String, Never> {
    Ok(match &self.named {
      Some(named) => format!("image: {}", named.at.display()),
      None => {
        let [red, green, blue] = self.color;
        format!("color: #{red:02x}{green:02x}{blue:02x}")
      }
    })
  }
}

impl Decode {
  #[must_use = "this effect does nothing until it is run"]
  pub fn prepare<Files: NonblockingFiles>(self) -> impl Effect<Prepared, io::Error, Files> {
    move |files: &mut Files| self.read(files)
  }

  fn read(self, files: &mut impl NonblockingFiles) -> io::Result<Prepared> {
    let (file, version) = open(&self.at, files)?;

    match VersionMatch::from(self.shown == Some(version)) {
      VersionMatch::Same => Ok(Prepared::Reuse(self.motion)),
      VersionMatch::Different => self.read_bytes(file, version),
    }
  }

  fn read_bytes(self, file: File, version: FileVersion) -> io::Result<Prepared> {
    let bytes =
      console_core_bounded_reads::run(&file, console_core_bounded_reads::bytes(MOST_FILE_BYTES))?;

    playback_size(&bytes)?;

    let after = console_operating_system_atomic_writes::run_shared(
      console_operating_system_atomic_writes::filesystem::file_metadata(),
      &file,
    )?;
    let Ok(observed) = FileVersion::read(&after);

    match VersionMatch::from(observed == version) {
      VersionMatch::Same => self.ready(bytes, version),
      VersionMatch::Different => Err(io::Error::other("wallpaper changed during reading")),
    }
  }

  fn ready(self, bytes: Vec<u8>, version: FileVersion) -> io::Result<Prepared> {
    let (size, pixels, content) = decode(bytes, self.ground)?;

    Ok(Prepared::Ready(Box::new(Ready {
      named: Named {
        at: self.at,
        version,
        motion: self.motion,
        content,
      },
      size,
      bytes: pixels,
    })))
  }
}

fn playback_size(bytes: &[u8]) -> io::Result<()> {
  let size = measured(bytes).map_err(io::Error::other)?;
  let pixels = u64::from(size.width).within_limits_multiply(u64::from(size.height));

  match (size.width, size.height, pixels) {
    (1..=MOST_SIDE, 1..=MOST_SIDE, 1..=MOST_PIXELS) => Ok(()),
    _ => Err(io::Error::other(
      "wallpaper dimensions exceed the playback limit",
    )),
  }
}

fn decode(file: Vec<u8>, ground: [u8; 3]) -> io::Result<(Size<u32>, Vec<u8>, Content)> {
  let playback = Playback::open(file, ground).map_err(io::Error::other)?;

  match playback {
    Playback::Still(picture) => still_pixels(picture),
    Playback::Animated(asset) => animated_pixels(asset),
  }
}

fn still_pixels(picture: Picture) -> io::Result<(Size<u32>, Vec<u8>, Content)> {
  let mut pixels = picture.bytes;

  for rgba in pixels.as_chunks_mut::<4>().0 {
    let [red, green, blue, alpha] = *rgba;

    *rgba = [blue, green, red, alpha];
  }

  Ok((picture.size, pixels, Content::Still))
}

fn animated_pixels(mut asset: Animation) -> io::Result<(Size<u32>, Vec<u8>, Content)> {
  let delay = asset.advance().map_err(io::Error::other)?;
  let Ok(picture) = asset.canvas();
  let bytes = pixels_for(picture, Vec::new())?;

  Ok((picture.size, bytes, Content::Animated { asset, delay }))
}

fn open(at: &Path, files: &mut impl NonblockingFiles) -> io::Result<(File, FileVersion)> {
  let file = open_nonblocking_read(at, LinkResolution::Follow).run(files)?;
  let metadata = console_operating_system_atomic_writes::run_shared(
    console_operating_system_atomic_writes::filesystem::file_metadata(),
    &file,
  )?;

  match (
    metadata.is_file(),
    metadata.len().checked_sub(1),
    metadata.len().cmp(&u64::from(MOST_FILE_BYTES)),
  ) {
    (true, Some(_), std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {
      let Ok(version) = FileVersion::read(&metadata);
      Ok((file, version))
    }
    _ => Err(io::Error::other(
      "wallpaper must be a nonempty, regular WebP within the playback limit",
    )),
  }
}

fn change_motion(named: &mut Named, motion: Motion) -> Result<Activation, Never> {
  match (named.motion, motion) {
    (Motion::Play, Motion::Play) | (Motion::Freeze, Motion::Freeze) => Ok(Activation::Unchanged),
    (Motion::Play, Motion::Freeze) | (Motion::Freeze, Motion::Play) => {
      named.motion = motion;
      let Ok(timing) = named.timing();
      Ok(Activation::Modified(timing))
    }
  }
}

fn pixels_for(picture: &Picture, mut buffer: Vec<u8>) -> io::Result<Vec<u8>> {
  buffer
    .try_reserve_exact(picture.bytes.len())
    .map_err(io::Error::other)?;
  buffer.resize(picture.bytes.len(), 0);
  let Ok(()) = update_pixels(picture, &mut buffer);
  Ok(buffer)
}

fn update_pixels(picture: &Picture, buffer: &mut [u8]) -> Result<(), Never> {
  for (pixel, [red, green, blue, _]) in buffer
    .as_chunks_mut::<4>()
    .0
    .iter_mut()
    .zip(picture.bytes.as_chunks::<4>().0)
  {
    *pixel = [*blue, *green, *red, 255];
  }

  Ok(())
}
