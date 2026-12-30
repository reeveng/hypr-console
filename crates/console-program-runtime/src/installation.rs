//! Write an installation before activating it through the supplied platform.

use core::marker::PhantomData;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

pub trait Platform {
  type Error;

  fn write(&mut self) -> Result<(), Self::Error>;

  fn activate(&mut self) -> Result<(), Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
  Platform(E),
  Incomplete,
}

enum State<E> {
  Writing,
  Activating,
  Finished(Result<(), E>),
}

enum Effect {
  Write,
  Activate,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Write => &[Service::FileSystem],
      Self::Activate => &[Service::Process],
    })
  }
}

enum Report<E> {
  Written(Result<(), E>),
  Activated(Result<(), E>),
}

fn installation_step<E>(
  state: State<E>,
  report: Report<E>,
) -> Result<(State<E>, Option<Effect>), Never> {
  match (state, report) {
    (State::Writing, Report::Written(Ok(()))) => Ok((State::Activating, Some(Effect::Activate))),
    (State::Writing, Report::Written(Err(fault))) => Ok((State::Finished(Err(fault)), None)),
    (State::Activating, Report::Activated(outcome)) => Ok((State::Finished(outcome), None)),
    (unchanged @ State::Writing, Report::Activated(_))
    | (unchanged @ State::Activating, Report::Written(_))
    | (unchanged @ State::Finished(_), Report::Written(_) | Report::Activated(_)) => {
      Ok((unchanged, None))
    }
  }
}

struct Installation<E>(PhantomData<E>);

#[doc = "Reject unknown services."]
#[doc = "Owner = the installer owns the staged program"]
#[doc = "Lifetime = 1 turn per installation report"]
#[doc = "Cost = 1 write followed by at most one activation"]
#[doc = "Failure = finish with the write or activation error"]
#[doc = "Recovery = start a new installation"]
#[doc = "Late events = ignore reports after finish or outside the active phase"]
#[doc = "Authorize Initialize by installer -> Write"]
#[doc = "Authorize Activated by activator -> none"]
#[doc = "Authorize Written by staging writer -> Activate"]
impl<E> SingleEffectMachine for Installation<E> {
  type Input = ();
  type State = State<E>;
  type Request = Report<E>;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<State<E>>,
  ) -> Result<SingleTransition<State<E>, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Writing,
      effect: Some(Effect::Write),
    })
  }

  fn handle(
    state: State<E>,
    report: Report<E>,
  ) -> Result<SingleTransition<State<E>, Effect>, Never> {
    let Ok((next, effect)) = installation_step(state, report);

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn install<CommandPlatform: Platform>()
-> impl crate::Effect<(), Error<CommandPlatform::Error>, CommandPlatform> {
  perform::<CommandPlatform>
}

fn perform<P: Platform>(platform: &mut P) -> Result<(), Error<P::Error>> {
  let program = Installation::program((), None, 2, |effect| {
    move |installing: &mut P| {
      Ok(match effect {
        Effect::Write => Report::Written(installing.write()),
        Effect::Activate => Report::Activated(installing.activate()),
      })
    }
  });

  match crate::Effect::run(program, platform) {
    Ok(State::Finished(result)) => result.map_err(Error::Platform),
    Ok(State::Writing | State::Activating) | Err(_) => Err(Error::Incomplete),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct TestPlatform {
    write: Result<(), &'static str>,
    activate: Result<(), &'static str>,
    completed: u8,
  }

  impl Platform for TestPlatform {
    type Error = &'static str;

    fn write(&mut self) -> Result<(), Self::Error> {
      assert_eq!(self.completed, 0);
      self.completed = 1;

      self.write
    }

    fn activate(&mut self) -> Result<(), Self::Error> {
      assert_eq!(self.completed, 1);
      self.completed = 2;

      self.activate
    }
  }

  #[test]
  fn writes_before_activation_and_stops_at_the_first_failure() {
    for (write, activate, expected, completed) in [
      (Ok(()), Ok(()), Ok(()), 2),
      (Err("write"), Ok(()), Err(Error::Platform("write")), 1),
      (Ok(()), Err("activate"), Err(Error::Platform("activate")), 2),
    ] {
      let mut platform = TestPlatform {
        write,
        activate,
        completed: 0,
      };

      let installation = install();
      assert_eq!(platform.completed, 0);
      assert_eq!(crate::Effect::run(installation, &mut platform), expected);
      assert_eq!(platform.completed, completed);
    }
  }
}
