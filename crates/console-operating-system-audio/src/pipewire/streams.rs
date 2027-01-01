//! Parent-bound output and capture, plus completion of independent recorders.

use console_operating_system_processes::pipe::LocalPipes;
use console_core_time::Duration;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitStatus};

use console_operating_system_processes::pipe::TimedPipe;
use console_operating_system::program_lifetime::{BoundToParent, alongside, terminate_and_wait};

use super::{LocalAudio, Output, playback, recording};
use crate::{Effect, Pcm};
use console_core_state_machine::Never;

#[derive(Clone, Copy)]
pub enum PlaybackApp {
  Music,
  Viewer,
}

fn media_properties(app: PlaybackApp, indexed_gain: Option<f64>) -> Result<String, Never> {
  let identity = match app {
    PlaybackApp::Music => "application.id = org.console.Music application.name = Music",
    PlaybackApp::Viewer => {
      "application.id = org.console.Viewer application.name = \"Media Viewer\""
    }
  };

  Ok(match indexed_gain {
    Some(gain) => format!("{{ {identity} console.balance.indexed-gain = {gain} }}"),
    None => format!("{{ {identity} }}"),
  })
}

pub struct Media {
  pub app: PlaybackApp,
  pub indexed_gain: Option<f64>,
  pub latency: Duration,
}

pub struct PlaybackStream {
  input: TimedPipe,
  _process: BoundToParent,
}

pub trait AttachedAudio {
  fn start_attached(&mut self, command: &mut Command) -> io::Result<BoundToParent>;

  fn finish_attached(
    &mut self,
    recorder: BoundToParent,
    wait: Duration,
  ) -> io::Result<ExitStatus>;

  fn finish_independent(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<()>;
}

impl AttachedAudio for LocalAudio {
  fn start_attached(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    alongside().run(command)
  }

  fn finish_attached(
    &mut self,
    mut recorder: BoundToParent,
    wait: Duration,
  ) -> io::Result<ExitStatus> {
    console_operating_system::program_lifetime::LocalSignals::run(
      recorder.terminate_and_wait(wait),
    )
  }

  fn finish_independent(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<()> {
    console_operating_system::program_lifetime::LocalSignals::run(terminate_and_wait(
      process, wait,
    ))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn play_stream<AudioService: AttachedAudio>(
  format: Pcm,
  media: Media,
) -> impl Effect<PlaybackStream, io::Error, AudioService> {
  move |audio: &mut AudioService| {
    let Ok(properties) = media_properties(media.app, media.indexed_gain);
    let Ok(mut command) = playback(
      format,
      Output {
        target: None,
        properties: Some(&properties),
        latency: Some(media.latency),
      },
    );
    let mut process = audio.start_attached(&mut command)?;
    let Ok(input) = process.take_stdin();
    let stdin = input.ok_or_else(|| io::Error::other("playback stream has no input"))?;
    let input_pipe = LocalPipes::run(TimedPipe::new(OwnedFd::from(stdin)))?;

    Ok(PlaybackStream {
      input: input_pipe,
      _process: process,
    })
  }
}

impl PlaybackStream {
  #[must_use = "this effect does nothing until it is run"]
  pub fn write_some<'stream>(
    samples: &[u8],
    wait: Duration,
  ) -> impl Effect<u32, io::Error, &'stream Self> {
    move |stream: &mut &'stream Self| LocalPipes::run(stream.input.write_some(samples, wait))
  }
}

pub struct Recording(BoundToParent);

impl Recording {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<AudioService: AttachedAudio>(
    format: Pcm,
    output: &Path,
  ) -> impl Effect<Self, io::Error, AudioService> {
    move |audio: &mut AudioService| {
      let Ok(mut command) = recording(format, output);
      let recorder = audio.start_attached(&mut command)?;

      Ok(Self(recorder))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn try_wait() -> impl Effect<Option<ExitStatus>, io::Error, Self> {
    |recording: &mut Self| console_program_lifetime::LocalChildren::run(recording.0.try_wait())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn finish<AudioService: AttachedAudio>(
    self,
    wait: Duration,
  ) -> impl Effect<ExitStatus, io::Error, AudioService> {
    move |audio: &mut AudioService| audio.finish_attached(self.0, wait)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn finish_recording<AudioService: AttachedAudio>(
  process: BorrowedFd<'_>,
  wait: Duration,
) -> impl Effect<(), io::Error, AudioService> {
  move |audio: &mut AudioService| audio.finish_independent(process, wait)
}
