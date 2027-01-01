//! Submit desktop cues and wait for volume previews to finish playing.

use std::fs::File;
use std::io::{self, Write};

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::Effect;
use console_program_lifetime::{Detached, LocalChildren};

use crate::{CueChild, LocalAudio, Pcm};

pub struct VolumePreview<'a> {
  pub target: &'a str,
  pub lock: File,
}

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum CueError {
    Start(fault: io::Error) => "could not start cue playback: {fault}",
    Write(fault: io::Error) => "could not write cue samples: {fault}",
    Drain(fault: io::Error) => "could not wait for the cue to finish: {fault}",
    Exit(status: std::process::ExitStatus) => "cue playback exited with {status}",
    MissingInput => "cue playback has no input",
    Incomplete => "cue playback did not finish setup",
  }
}

pub trait CuePlayback {
  fn start_cue(
    &mut self,
    format: Pcm,
    target: Option<&str>,
    lock: Option<File>,
  ) -> io::Result<CueChild>;

  fn write_samples(&mut self, input: std::process::ChildStdin, samples: &[u8]) -> io::Result<()>;

  fn wait(&mut self, child: &mut Detached) -> io::Result<std::process::ExitStatus>;
}

impl CuePlayback for LocalAudio {
  fn start_cue(
    &mut self,
    format: Pcm,
    target: Option<&str>,
    lock: Option<File>,
  ) -> io::Result<CueChild> {
    LocalAudio::start_cue(self, format, target, lock)
  }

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
}

#[must_use = "this effect does nothing until it is run"]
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
  let (preview_target, mut lock) = match preview {
    Some(reservation) => (Some(reservation.target), Some(reservation.lock)),
    None => (None, None),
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
        let Ok(reply) = perform(reservation, operation, *audio_2);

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
    Ok(Phase::Finished(result)) => result,
    Ok(Phase::Starting(_) | Phase::Writing | Phase::Reaping(_)) | Err(_) => {
      Err(CueError::Incomplete)
    }
  }
}

enum Reply {
  Started(io::Result<CueChild>),
  Written {
    child: CueChild,
    result: Result<(), CueError>,
  },
  Reaped(Result<(), CueError>),
  InvalidEffect,
}

enum Phase<'a> {
  Starting(&'a [u8]),
  Writing,
  Reaping(Result<(), CueError>),
  Finished(Result<(), CueError>),
}

enum Operation<'a> {
  Start {
    format: Pcm,
    preview_target: Option<&'a str>,
  },
  Write {
    child: CueChild,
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

#[doc = "Owner = audio cue driver"]
#[doc = "Lifetime = 1 child through reap"]
#[doc = "Cost = 1 process operation per turn"]
#[doc = "Failure = Keep the write error through reap"]
#[doc = "Recovery = Start a new cue after cleanup"]
#[doc = "Late events = Only the matching phase advances the child"]
#[doc = "Authorize Initialize by cue caller -> Custom"]
#[doc = "Authorize InvalidEffect by driver -> none"]
#[doc = "Authorize Reaped by child owner -> none"]
#[doc = "Authorize Started by process service -> Custom"]
#[doc = "Authorize Written by audio writer -> Custom"]
#[doc = "Forbid Fork, Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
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
        (Phase::Finished(Err(CueError::Start(fault))), None)
      }
      (Phase::Writing, Reply::Written { child, result }) => match child {
        CueChild::Background(_) => (Phase::Finished(result), None),
        CueChild::Preview(handle) => (Phase::Reaping(result), Some(Operation::Reap(handle))),
      },
      (Phase::Reaping(result), Reply::Reaped(reaped)) => {
        (Phase::Finished(result.and(reaped)), None)
      }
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
  audio: &mut impl CuePlayback,
) -> Result<Reply, Never> {
  Ok(match operation {
    Operation::Start {
      format,
      preview_target,
    } => Reply::Started(audio.start_cue(format, preview_target, reservation.take())),
    Operation::Write { mut child, samples } => {
      let Ok(input) = match &mut child {
        CueChild::Preview(handle) => handle.take_stdin(),
        CueChild::Background(input) => Ok(input.take()),
      };
      let result = match input {
        Some(input_2) => audio
          .write_samples(input_2, samples)
          .map_err(CueError::Write),
        None => Err(CueError::MissingInput),
      };

      Reply::Written { child, result }
    }
    Operation::Reap(mut child) => Reply::Reaped(match audio.wait(&mut child) {
      Ok(status) => match status.code() {
        Some(0) => Ok(()),
        Some(_) | None => Err(CueError::Exit(status)),
      },
      Err(fault) => Err(CueError::Drain(fault)),
    }),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Sample;

  #[test]
  fn a_background_write_finishes_without_waiting_for_the_registered_child() {
    let Ok(after) = Cue::handle(
      Phase::Writing,
      Reply::Written {
        child: CueChild::Background(None),
        result: Err(CueError::MissingInput),
      },
    );
    assert!(after.effect.is_none());
    assert!(matches!(
      after.state,
      Phase::Finished(Err(CueError::MissingInput))
    ));
  }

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
    assert!(matches!(
      after.state,
      Phase::Finished(Err(CueError::Start(_)))
    ));
  }
}
