//! Parent-bound output and capture, plus completion of independent recorders.

use console_operating_system_linux::program_lifetime::LocalPipes;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::Duration;

use console_operating_system_linux::program_lifetime::{
  BoundToParent, TimedPipe, alongside, interrupt_and_wait,
};
use rustix::process::Signal;

use super::{LocalAudio, Output, media_properties, playback, recording};
use crate::{Effect, Pcm};

#[derive(Clone, Copy)]
pub enum PlaybackApp {
  Music,
  Viewer,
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
    console_operating_system_linux::program_lifetime::LocalSignals::run(
      recorder.interrupt_and_wait(Signal::INT, wait),
    )
  }

  fn finish_independent(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<()> {
    console_operating_system_linux::program_lifetime::LocalSignals::run(interrupt_and_wait(
      process,
      Signal::INT,
      wait,
    ))
  }
}

#[must_use]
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
  #[must_use]
  pub fn write_some<'stream>(
    samples: &[u8],
    wait: Duration,
  ) -> impl Effect<u32, io::Error, &'stream Self> {
    move |stream: &mut &'stream Self| LocalPipes::run(stream.input.write_some(samples, wait))
  }
}

pub struct Recording(BoundToParent);

impl Recording {
  #[must_use]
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

  #[must_use]
  pub fn try_wait() -> impl Effect<Option<ExitStatus>, io::Error, Self> {
    |recording: &mut Self| {
      console_operating_system_linux::program_lifetime::LocalChildren::run(recording.0.try_wait())
    }
  }

  #[must_use]
  pub fn finish<AudioService: AttachedAudio>(
    self,
    wait: Duration,
  ) -> impl Effect<ExitStatus, io::Error, AudioService> {
    move |audio: &mut AudioService| audio.finish_attached(self.0, wait)
  }
}

#[must_use]
pub fn finish_recording<AudioService: AttachedAudio>(
  process: BorrowedFd<'_>,
  wait: Duration,
) -> impl Effect<(), io::Error, AudioService> {
  move |audio: &mut AudioService| audio.finish_independent(process, wait)
}
