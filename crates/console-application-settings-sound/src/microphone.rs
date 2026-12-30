//! Each edit addresses the source shown on the page. A slider step reads its
//! current level first, since another step can arrive before the next redraw.

use crate::MicrophoneSettings;
use crate::sound::VolumeStep;
use console_application_settings_controls::{Reading, level::Step};
use console_core_audio_stream_contract::microphone::{self, Change, Microphones, Mute};
use console_core_effect::portable::Effect;

use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Clone, Copy)]
pub(super) enum Edit {
  Select,
  Mute(Mute),
  Adjust(Step),
}

enum State<E> {
  Reading(Step),
  Writing,
  Finished(Result<(), E>),
}

enum Reply<E> {
  Level(Result<i32, E>),
  Written(Result<(), E>),
}

#[derive(Debug, PartialEq, Eq)]
enum Work {
  ReadLevel,
  Write(Change),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Audio])
  }
}

struct Microphone<E>(core::marker::PhantomData<E>);

#[doc = "Owner = Microphone control"]
#[doc = "Lifetime = 1 microphone edit"]
#[doc = "Cost = 1 level read and one write at most"]
#[doc = "Failure = Provider errors finish the edit."]
#[doc = "Recovery = A new adjustment reads the current level again."]
#[doc = "Late events = Out-of-phase replies leave the edit unchanged."]
#[doc = "Authorize Initialize by sound settings -> ReadLevel, Write"]
#[doc = "Authorize Level by audio provider -> Write"]
#[doc = "Authorize Written by audio provider -> none"]
impl<E> SingleEffectMachine for Microphone<E> {
  type Input = Edit;
  type State = State<E>;
  type Request = Reply<E>;
  type Effect = Work;

  fn initialize(
    edit: &Edit,
    previous: Option<State<E>>,
  ) -> Result<SingleTransition<State<E>, Work>, Never> {
    let (state, effect) = match (previous, *edit) {
      (Some(state), _) => (state, None),
      (None, Edit::Select) => (State::Writing, Some(Work::Write(Change::Select))),
      (None, Edit::Mute(mute)) => (State::Writing, Some(Work::Write(Change::SetMute(mute)))),
      (None, Edit::Adjust(step)) => (State::Reading(step), Some(Work::ReadLevel)),
    };

    Ok(SingleTransition { state, effect })
  }

  fn handle(state: State<E>, reply: Reply<E>) -> Result<SingleTransition<State<E>, Work>, Never> {
    let next = match (state, reply) {
      (State::Reading(step), Reply::Level(Ok(from))) => return stepped(from, step),
      (State::Reading(_), Reply::Level(Err(fault))) => State::Finished(Err(fault)),
      (State::Writing, Reply::Written(result)) => State::Finished(result),
      (unchanged, Reply::Level(_) | Reply::Written(_)) => unchanged,
    };

    Ok(SingleTransition {
      state: next,
      effect: None,
    })
  }
}

fn stepped<E>(from: i32, step: Step) -> Result<SingleTransition<State<E>, Work>, Never> {
  let Ok(change) = VolumeStep::adjust(from, step);

  match change {
    None => Ok(SingleTransition {
      state: State::Finished(Ok(())),
      effect: None,
    }),
    Some(write) => Ok(SingleTransition {
      state: State::Writing,
      effect: Some(Work::Write(Change::SetVolume {
        from: write.from,
        to: write.to,
      })),
    }),
  }
}

impl Work {
  #[must_use = "this effect does nothing until it is run"]
  fn perform<P: Microphones>(self, source: &str) -> impl Effect<Reply<P::Error>, Never, P> {
    move |provider: &mut P| {
      Ok(match self {
        Self::ReadLevel => Reply::Level(microphone::level(source).run(provider)),
        Self::Write(change) => Reply::Written(microphone::change(source, change).run(provider)),
      })
    }
  }
}

impl Edit {
  #[must_use = "this effect does nothing until it is run"]
  fn effect<P: Microphones>(self, source: &str) -> impl Effect<State<P::Error>, Never, P> {
    Microphone::program(self, None, 2, move |work| work.perform(source))
      .result()
      .map(|turn| match turn {
        Ok(state) => state,
        Err(pending) => pending.state,
      })
  }

  pub(super) fn apply<P: MicrophoneSettings>(self, source: &str) -> Result<(), Never> {
    let Ok(mut provider) = P::microphones(Reading::Fresh);
    let Ok(result) = self.effect(source).run(&mut provider);

    match result {
      State::Finished(Ok(())) => {}
      State::Finished(Err(fault)) => {
        console_core_logging::warn!("could not change microphone {source}: {fault}")
      }
      State::Reading(_) | State::Writing => {
        console_core_logging::warn!("incomplete microphone edit")
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_audio_stream_contract::microphone::Inputs;
  use std::io;

  struct TestAudio {
    level: Option<i32>,
    changes: Vec<Change>,
  }

  impl Microphones for TestAudio {
    type Error = io::Error;

    fn inputs(&mut self) -> io::Result<Inputs> {
      Ok(Inputs::default())
    }

    fn level(&mut self, device: &str) -> io::Result<i32> {
      assert_eq!(device, "usb");
      self
        .level
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn change(&mut self, device: &str, change: Change) -> io::Result<()> {
      assert_eq!(device, "usb");
      self.changes.push(change);
      Ok(())
    }
  }

  #[test]
  fn edits_use_the_named_input_and_never_unmute_on_adjustment() {
    let mut service = TestAudio {
      level: Some(98),
      changes: Vec::new(),
    };

    for edit in [Edit::Select, Edit::Mute(Mute::Muted), Edit::Adjust(Step(1))] {
      let Ok(state) = edit.effect("usb").run(&mut service);
      assert!(matches!(state, State::Finished(Ok(()))));
    }

    assert_eq!(
      service.changes,
      [
        Change::Select,
        Change::SetMute(Mute::Muted),
        Change::SetVolume { from: 98, to: 100 }
      ]
    );
  }

  #[test]
  fn a_missing_device_or_a_level_at_the_limit_produces_no_write() {
    let mut service = TestAudio {
      level: None,
      changes: Vec::new(),
    };
    let Ok(missing) = Edit::Adjust(Step(1)).effect("usb").run(&mut service);
    assert!(matches!(missing, State::Finished(Err(_unplugged))));
    service.level = Some(0);
    let Ok(silent) = Edit::Adjust(Step(-1)).effect("usb").run(&mut service);
    assert!(matches!(silent, State::Finished(Ok(()))));
    assert!(service.changes.is_empty());
  }
}
