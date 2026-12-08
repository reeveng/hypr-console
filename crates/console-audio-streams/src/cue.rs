//! Submit desktop cues and wait for volume previews to finish playing.

use std::fmt;
use std::fs::File;
use std::io::{self, Write};

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::Effect;
use console_program_lifetime::{Detached, LocalChildren};

use crate::pipewire;
use crate::{AudioRecorder, LocalAudio, Pcm};

pub struct VolumePreview<'a> {
  pub target: &'a str,
  pub lock: File,
}

#[derive(Debug)]
pub enum CueError {
  Start(io::Error),
  Write(io::Error),
  Drain(io::Error),
  Exit(std::process::ExitStatus),
  MissingInput,
  Incomplete,
}

impl fmt::Display for CueError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Start(fault) => write!(to, "could not start cue playback: {fault}"),
      Self::Write(fault) => write!(to, "could not write cue samples: {fault}"),
      Self::Drain(fault) => write!(to, "could not wait for the cue to finish: {fault}"),
      Self::Exit(status) => write!(to, "cue playback exited with {status}"),
      Self::MissingInput => to.write_str("cue playback has no input"),
      Self::Incomplete => to.write_str("cue playback did not finish setup"),
    }
  }
}

pub trait CuePlayback: AudioRecorder {
  fn write_samples(&mut self, input: std::process::ChildStdin, samples: &[u8]) -> io::Result<()>;

  fn wait(&mut self, child: &mut Detached) -> io::Result<std::process::ExitStatus>;

  fn reap_in_background(&mut self, child: Detached) -> Result<(), Never>;
}

impl CuePlayback for LocalAudio {
  fn write_samples(
    &mut self,
    mut input: std::process::ChildStdin,
    samples: &[u8],
  ) -> io::Result<()> {
    input.write_all(samples)
  }

  fn wait(&mut self, child: &mut Detached) -> io::Result<std::process::ExitStatus> {
    LocalChildren::run(child.wait())
  }

  fn reap_in_background(&mut self, child: Detached) -> Result<(), Never> {
    reap(child)
  }
}

#[cfg(target_os = "linux")]
fn reap(child: Detached) -> Result<(), Never> {
  console_operating_system_linux::program_runtime::commands::reap_in_background(child)
}

#[cfg(not(target_os = "linux"))]
fn reap(child: Detached) -> Result<(), Never> {
  use std::sync::OnceLock;
  use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
  use std::time::Duration;

  use console_program_lifetime::Still;
  use console_program_lifetime::threads::{LocalThreads, let_go, spawn};

  static REAPER: OnceLock<Option<SyncSender<Detached>>> = OnceLock::new();
  let worker = REAPER.get_or_init(|| {
    let (send, receive) = sync_channel::<Detached>(64);
    let started = LocalThreads::run(spawn(std::thread::Builder::new(), move || {
      let mut children = Vec::new();

      loop {
        let arrival = match children.is_empty() {
          true => receive.recv().map_err(|_| RecvTimeoutError::Disconnected),
          false => receive.recv_timeout(Duration::from_millis(100)),
        };
        match arrival {
          Ok(child) => children.push(child),
          Err(RecvTimeoutError::Timeout) => {}
          Err(RecvTimeoutError::Disconnected) => return,
        }
        children.retain_mut(|child| {
          let Ok(still) = LocalChildren::run(child.still());
          still == Still::Running
        });
      }
    }));

    match started {
      Ok(worker) => {
        let Ok(()) = let_go(worker);
        Some(send)
      }
      Err(fault) => {
        console_core_logging::warn!("could not start cue reaper: {fault}");
        None
      }
    }
  });
  let mut remaining = match worker {
    Some(worker) => match worker.send(child) {
      Ok(()) => return Ok(()),
      Err(stopped) => stopped.0,
    },
    None => child,
  };
  match LocalChildren::run(remaining.wait()) {
    Ok(_) => {}
    Err(fault) => console_core_logging::warn!("could not reap cue playback: {fault}"),
  }

  Ok(())
}

#[must_use]
pub fn play_cue<Dependency: CuePlayback>(
  format: Pcm,
  samples: &[u8],
  preview: Option<VolumePreview<'_>>,
) -> impl crate::Effect<(), CueError, Dependency> {
  move |audio: &mut Dependency| play_with(format, samples, preview, audio)
}

fn play_with(
  format: Pcm,
  samples: &[u8],
  preview: Option<VolumePreview<'_>>,
  audio: &mut impl CuePlayback,
) -> Result<(), CueError> {
  let (preview_target, mut lock, completion) = match preview {
    Some(reservation) => (
      Some(reservation.target),
      Some(reservation.lock),
      Completion::Wait,
    ),
    None => (None, None, Completion::Background),
  };
  let Ok(first) = Cue::initialize(
    &Cue {
      format,
      samples,
      preview_target,
    },
    None,
  );

  match Cue::run_effects(
    first,
    3,
    &mut (&mut lock, audio),
    |(reservation, audio_2), effect| match effect {
      Effect::Custom(operation) => {
        let Ok(reply) = perform(reservation, operation, completion, *audio_2);

        reply
      }
      Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_) => Reply::InvalidEffect,
    },
  ) {
    Ok(Phase::Done(result)) => result,
    Ok(Phase::Starting(_) | Phase::Writing | Phase::Reaping(_)) | Err(_) => {
      Err(CueError::Incomplete)
    }
  }
}

#[derive(Clone, Copy)]
enum Completion {
  Background,
  Wait,
}

enum Reply {
  Started(io::Result<Detached>),
  Written {
    child: Detached,
    result: Result<(), CueError>,
  },
  Reaped(Result<(), CueError>),
  InvalidEffect,
}

enum Phase<'a> {
  Starting(&'a [u8]),
  Writing,
  Reaping(Result<(), CueError>),
  Done(Result<(), CueError>),
}

enum Operation<'a> {
  Start {
    format: Pcm,
    preview_target: Option<&'a str>,
  },
  Write {
    child: Detached,
    samples: &'a [u8],
  },
  Reap(Detached),
}

impl EffectDependencies for Operation<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Start { .. } => &[Service::Audio, Service::Process],
      Self::Write { .. } => &[Service::Audio],
      Self::Reap(_) => &[Service::Process],
    })
  }
}

struct Cue<'a> {
  format: Pcm,
  samples: &'a [u8],
  preview_target: Option<&'a str>,
}

impl<'a> SingleEffectMachine for Cue<'a> {
  type Input = Self;
  type State = Phase<'a>;
  type Request = Reply;
  type Effect = Effect<Operation<'a>>;

  fn initialize(
    cue: &Self::Input,
    _: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: Phase::Starting(cue.samples),
      effect: Some(Effect::Custom(Operation::Start {
        format: cue.format,
        preview_target: cue.preview_target,
      })),
    })
  }

  fn handle(
    state: Self::State,
    reply: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (next, operation) = match (state, reply) {
      (Phase::Starting(samples), Reply::Started(Ok(child))) => {
        (Phase::Writing, Some(Operation::Write { child, samples }))
      }
      (Phase::Starting(_), Reply::Started(Err(fault))) => {
        (Phase::Done(Err(CueError::Start(fault))), None)
      }
      (Phase::Writing, Reply::Written { child, result }) => {
        (Phase::Reaping(result), Some(Operation::Reap(child)))
      }
      (Phase::Reaping(result), Reply::Reaped(reaped)) => (Phase::Done(result.and(reaped)), None),
      (
        phase,
        Reply::Started(_) | Reply::Written { .. } | Reply::Reaped(_) | Reply::InvalidEffect,
      ) => (phase, None),
    };

    Ok(SingleTransition {
      state: next,
      effect: operation.map(Effect::Custom),
    })
  }
}

fn perform(
  reservation: &mut Option<File>,
  operation: Operation<'_>,
  completion: Completion,
  audio: &mut impl CuePlayback,
) -> Result<Reply, Never> {
  Ok(match operation {
    Operation::Start {
      format,
      preview_target,
    } => {
      let Ok(mut command) = pipewire::cue(format, preview_target, reservation.take());

      Reply::Started(audio.start_independent(&mut command))
    }
    Operation::Write { mut child, samples } => {
      let Ok(input) = child.take_stdin();
      let result = match input {
        Some(input_2) => audio
          .write_samples(input_2, samples)
          .map_err(CueError::Write),
        None => Err(CueError::MissingInput),
      };

      Reply::Written { child, result }
    }
    Operation::Reap(mut child) => match completion {
      Completion::Background => {
        let Ok(()) = audio.reap_in_background(child);

        Reply::Reaped(Ok(()))
      }
      Completion::Wait => Reply::Reaped(match audio.wait(&mut child) {
        Ok(status) => match status.success().then_some(()) {
          Some(()) => Ok(()),
          None => Err(CueError::Exit(status)),
        },
        Err(fault) => Err(CueError::Drain(fault)),
      }),
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Sample;

  #[test]
  fn failed_start_finishes_without_writing_or_reaping() {
    let cue = Cue {
      format: Pcm {
        rate_hz: 48_000,
        channels: 1,
        sample: Sample::I16,
      },
      samples: &[0, 0],
      preview_target: Some("speakers"),
    };
    let Ok(first) = Cue::initialize(&cue, None);
    assert!(matches!(
      first.effect,
      Some(Effect::Custom(Operation::Start {
        preview_target: Some("speakers"),
        ..
      }))
    ));
    let fault = io::Error::from(io::ErrorKind::NotFound);
    let Ok(after) = Cue::handle(first.state, Reply::Started(Err(fault)));

    assert!(after.effect.is_none());
    assert!(matches!(after.state, Phase::Done(Err(CueError::Start(_)))));
  }
}
