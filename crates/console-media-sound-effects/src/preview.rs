//! Keep the newest volume preview while the current bell drains.
//!
//! The worker releases its player lock under the mailbox lock so a sender
//! cannot leave a request between the last read and the worker's exit.

use std::cmp::Ordering;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use console_media_audio_streams::{CuePlayback, LocalAudio, VolumePreview, play_cue};
use console_core_arguments::{Flag, Takes};
use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer, filesystem, publish, read_text};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;
use console_core_iteration::{Step, iterate};
use console_device_locations::{LocalPlaces, Locations};
use console_device_preferences::{LocalDefaults, Store};
use console_operating_system::program_runtime::commands::spawn_in_background;

use crate::{CUE_PCM, Effect, PlaybackError, SoundEffects, volume_samples};

pub const DRAIN: Flag = Flag {
  spelling: "--drain-volume-previews",
  takes: Takes::None,
  about: "play pending volume previews for this session",
};

pub trait PreviewServices {
  type Places: Locations;
  type Files: filesystem::FileSystem + Reader + Writer;
  type Settings: Store;
  type Audio: CuePlayback;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn settings(&mut self) -> &mut Self::Settings;

  fn audio(&mut self) -> &mut Self::Audio;

  fn lock(&mut self, file: &File) -> io::Result<()>;

  fn try_lock(&mut self, file: &File) -> Result<(), TryLockError>;

  fn duplicate_lock(&mut self, file: &File) -> io::Result<File>;

  fn start_worker(&mut self) -> io::Result<()>;
}

pub struct LocalPreview {
  places: LocalPlaces,
  files: LocalFiles,
  settings: LocalDefaults,
  audio: LocalAudio,
}

impl Default for LocalPreview {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalFiles,
      settings: LocalDefaults,
      audio: LocalAudio,
    }
  }
}

impl LocalPreview {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl PreviewServices for LocalPreview {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Settings = LocalDefaults;
  type Audio = LocalAudio;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn settings(&mut self) -> &mut Self::Settings {
    &mut self.settings
  }

  fn audio(&mut self) -> &mut Self::Audio {
    &mut self.audio
  }

  fn lock(&mut self, file: &File) -> io::Result<()> {
    file.lock()
  }

  fn try_lock(&mut self, file: &File) -> Result<(), TryLockError> {
    file.try_lock()
  }

  fn duplicate_lock(&mut self, file: &File) -> io::Result<File> {
    file.try_clone()
  }

  fn start_worker(&mut self) -> io::Result<()> {
    let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::SoundEffect.command());
    command
      .arg(DRAIN.spelling)
      .stdin(Stdio::null())
      .stdout(Stdio::null());
    spawn_in_background().run(&mut command).map(drop)
  }
}

struct Mailbox<'a> {
  pending: PathBuf,
  runtime: &'a Path,
  _guard: File,
}

fn lock_file(path: &Path, files: &mut impl Writer) -> io::Result<File> {
  console_operating_system_atomic_writes::open_lock_file(path).run(files)
}

impl<'a> Mailbox<'a> {
  fn lock(runtime: &'a Path, services: &mut impl PreviewServices) -> io::Result<Self> {
    let guard = lock_file(
      &runtime.join("console-volume-preview-mailbox.lock"),
      services.files(),
    )?;
    services.lock(&guard)?;

    Ok(Self {
      pending: runtime.join("console-volume-preview.pending"),
      runtime,
      _guard: guard,
    })
  }

  fn reserve_player(&self, services: &mut impl PreviewServices) -> io::Result<Option<File>> {
    let player = lock_file(
      &self.runtime.join("console-volume-preview.lock"),
      services.files(),
    )?;

    match services.try_lock(&player) {
      Ok(()) => Ok(Some(player)),
      Err(TryLockError::WouldBlock) => Ok(None),
      Err(TryLockError::Error(fault)) => Err(fault),
    }
  }

  fn replace(&self, sink: &str, services: &mut impl PreviewServices) -> io::Result<()> {
    publish(&self.pending, sink.as_bytes())
      .run(services.files())
      .map_err(io::Error::other)
  }

  fn take(&self, services: &mut impl PreviewServices) -> io::Result<Option<String>> {
    match read_text(&self.pending).run(services.files()) {
      Ok(sink) => {
        filesystem::remove_file(&self.pending).run(services.files())?;

        Ok(Some(sink))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(None),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn play_volume<Dependency: PreviewServices>(
  sink: &str,
) -> impl Effect<(), PlaybackError, Dependency> {
  move |services: &mut Dependency| submit(sink, services).map_err(PlaybackError::Preview)
}

fn submit(sink: &str, services: &mut impl PreviewServices) -> io::Result<()> {
  let Ok(runtime) = console_device_locations::runtime_or_user().run(services.places());
  let mailbox = Mailbox::lock(&runtime, services)?;
  mailbox.replace(sink, services)?;
  let player = mailbox.reserve_player(services)?;

  match player {
    Some(_reserved_until_launch) => services.start_worker(),
    None => Ok(()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn drain<Dependency: PreviewServices>() -> impl Effect<(), PlaybackError, Dependency> {
  |services: &mut Dependency| run_player(services).map_err(PlaybackError::Preview)
}

fn run_player(services: &mut impl PreviewServices) -> io::Result<()> {
  let Ok(runtime) = console_device_locations::runtime_or_user().run(services.places());
  let mailbox = Mailbox::lock(&runtime, services)?;
  let reservation = mailbox.reserve_player(services)?;
  let player = match reservation {
    Some(reserved) => reserved,
    None => return Ok(()),
  };

  iterate(
    (mailbox, player, services),
    |(locked, playing, services_2)| {
      let sink = match locked.take(services_2) {
        Ok(Some(sink)) => sink,
        Ok(None) => {
          drop(playing);

          return Ok(Step::Halt(Ok(())));
        }
        Err(fault) => {
          drop(playing);

          return Ok(Step::Halt(Err(fault)));
        }
      };
      drop(locked);

      match play(&sink, &playing, services_2) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("could not play the volume preview: {fault}"),
      }

      Ok(match Mailbox::lock(&runtime, services_2) {
        Ok(next) => Step::Again((next, playing, services_2)),
        Err(fault) => Step::Halt(Err(fault)),
      })
    },
  )
  .map_err(io::Error::other)?
}

fn play(
  sink: &str,
  player: &File,
  services: &mut impl PreviewServices,
) -> Result<(), PlaybackError> {
  let Ok(effects) = SoundEffects::current().run(services.settings());

  match effects {
    SoundEffects::Off => return Ok(()),
    SoundEffects::On => {}
  }

  let sound = volume_samples().map_err(PlaybackError::Cue)?;
  let lock = services
    .duplicate_lock(player)
    .map_err(PlaybackError::Preview)?;

  play_cue(CUE_PCM, &sound, Some(VolumePreview { target: sink, lock }))
    .run(services.audio())
    .map_err(PlaybackError::Output)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rapid_requests_keep_only_the_latest_target_during_playback() -> io::Result<()> {
    let runtime = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("volume-preview"),
    )
    .map_err(io::Error::other)?;
    let mut services = LocalPreview::default();
    let mailbox = Mailbox::lock(&runtime, &mut services)?;
    let reserved = mailbox.reserve_player(&mut services)?;
    let player = reserved.ok_or_else(|| io::Error::other("player busy"))?;
    mailbox.replace("speakers", &mut services)?;
    let first = mailbox.take(&mut services)?;
    assert_eq!(first.as_deref(), Some("speakers"));
    drop(mailbox);

    let while_playing = Mailbox::lock(&runtime, &mut services)?;
    let busy = prepare_busy(&mut services, &while_playing)?;
    assert!(busy.is_none());
    let latest = while_playing.take(&mut services)?;
    assert_eq!(latest.as_deref(), Some("headphones"));
    let empty = while_playing.take(&mut services)?;
    assert_eq!(empty, None);

    drop(player);
    let finished = while_playing.reserve_player(&mut services)?;
    assert!(finished.is_some());
    drop(finished);
    drop(while_playing);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(runtime),
    )
  }

  #[cfg(test)]
  fn prepare_busy(
    services: &mut LocalPreview,
    while_playing: &Mailbox<'_>,
  ) -> io::Result<Option<File>> {
    while_playing.replace("speakers", services)?;
    while_playing.replace("headphones", services)?;
    while_playing.reserve_player(services)
  }
}
