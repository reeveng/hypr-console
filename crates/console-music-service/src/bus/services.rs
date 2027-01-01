//! Host services used by the music player's D-Bus driver.

use std::io;
use std::path::{Path, PathBuf};

use console_operating_system_sleep_inhibition::Inhibitor;
use console_operating_system_atomic_writes::{LocalFiles, filesystem::FileSystem};
use console_operating_system_directory_listing::LocalDirectories;
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_core_randomness::{Randomness, SystemRandomness};
use console_program_response_times::{LocalTiming, TimingSources, writing::Journal};

use crate::bookmark::BookmarkStorage;
use crate::library;
use crate::loudness::{self, AlbumGain, LocalLoudness};
use crate::sounding::LocalPlayback;

use super::Effect;

pub trait PlayerServices: BookmarkStorage<Files: FileSystem> {
  type Timing: TimingSources + Journal;
  type Playback: Inhibitor;
  type Entropy: Randomness<Error = io::Error>;

  fn paths(&mut self) -> &mut (Self::Places, Self::Files);

  fn timing(&mut self) -> &mut Self::Timing;

  fn playback(&mut self) -> &mut Self::Playback;

  fn randomness(&mut self) -> &mut Self::Entropy;

  fn absolute(&mut self, path: &Path) -> io::Result<PathBuf>;

  fn songs_under(&mut self, folder: &Path) -> Result<Vec<PathBuf>, Never>;

  fn album_gain(&mut self, tracks: &[PathBuf]) -> Result<Option<AlbumGain>, Never>;
}

pub struct LocalPlayer {
  paths: (LocalPlaces, LocalFiles),
  timing: LocalTiming,
  playback: LocalPlayback,
  randomness: SystemRandomness,
}

impl LocalPlayer {
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      paths: (LocalPlaces, LocalFiles),
      timing: LocalTiming,
      playback: LocalPlayback::default(),
      randomness: SystemRandomness,
    })
  }
}

impl BookmarkStorage for LocalPlayer {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.paths.0
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.paths.1
  }
}

impl PlayerServices for LocalPlayer {
  type Timing = LocalTiming;
  type Playback = LocalPlayback;
  type Entropy = SystemRandomness;

  fn paths(&mut self) -> &mut (Self::Places, Self::Files) {
    &mut self.paths
  }

  fn timing(&mut self) -> &mut Self::Timing {
    &mut self.timing
  }

  fn playback(&mut self) -> &mut Self::Playback {
    &mut self.playback
  }

  fn randomness(&mut self) -> &mut Self::Entropy {
    &mut self.randomness
  }

  fn absolute(&mut self, path: &Path) -> io::Result<PathBuf> {
    std::path::absolute(path)
  }

  fn songs_under(&mut self, folder: &Path) -> Result<Vec<PathBuf>, Never> {
    library::songs_under(folder).run(&mut (LocalDirectories, LocalFiles))
  }

  fn album_gain(&mut self, tracks: &[PathBuf]) -> Result<Option<AlbumGain>, Never> {
    LocalLoudness::run(loudness::album_gain(tracks))
  }
}
