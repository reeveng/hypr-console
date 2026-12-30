//! Bring up the user services after swapping in a generation, then verify them before keeping it.

use std::marker::PhantomData;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::unapplied::Unapplied;

pub(crate) struct Checked<'a> {
  pub(crate) attempted: Vec<&'a String>,
  pub(crate) failed: Vec<String>,
}

pub(crate) enum State {
  Reloading,
  Starting,
  Checking,
  Restoring,
  Finished(Result<(), Unapplied>),
}

pub(crate) enum Effect<'a> {
  Reload,
  Start,
  Check(Vec<&'a String>),
  Restore(Checked<'a>),
}

impl EffectDependencies for Effect<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Reload => &[Service::Process],
      Self::Start => &[
        Service::Console,
        Service::FileSystem,
        Service::Input,
        Service::Process,
      ],
      Self::Check(_) => &[Service::Compute, Service::Console, Service::Process],
      Self::Restore(_) => &[Service::Console, Service::FileSystem, Service::Process],
    })
  }
}

pub(crate) enum Report<'a> {
  ReloadAttempted,
  Started(Vec<&'a String>),
  Checked(Checked<'a>),
  Restored(Vec<String>),
}

pub(crate) struct Startup<'a>(PhantomData<&'a ()>);

#[doc = "Owner = the startup job owns its attempted services"]
#[doc = "Lifetime = 1 turn per service report"]
#[doc = "Cost = 1 operation per turn"]
#[doc = "Failure = restore services after a failed health check"]
#[doc = "Recovery = report restoration results to the manifest driver"]
#[doc = "Late events = accept only the report for the current phase"]
#[doc = "Authorize Initialize by manifest driver -> Reload"]
#[doc = "Authorize Checked by health checker -> Restore"]
#[doc = "Authorize ReloadAttempted by service manager -> Start"]
#[doc = "Authorize Restored by restoration driver -> none"]
#[doc = "Authorize Started by service manager -> Check"]
impl<'a> SingleEffectMachine for Startup<'a> {
  type Input = ();
  type State = State;
  type Request = Report<'a>;
  type Effect = Effect<'a>;

  fn initialize(
    _input: &(),
    _previous: Option<State>,
  ) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    Ok(SingleTransition {
      state: State::Reloading,
      effect: Some(Effect::Reload),
    })
  }

  fn handle(
    state: State,
    report: Report<'a>,
  ) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    match (state, report) {
      (State::Reloading, Report::ReloadAttempted) => {
        let (next, effect) = (State::Starting, Some(Effect::Start));
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Starting, Report::Started(attempted)) => {
        let (next, effect) = { (State::Checking, Some(Effect::Check(attempted))) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued(split_rest.0, split_rest.1),
    }
  }
}

impl<'a> Startup<'a> {
  fn handle_continued(
    state: State,
    report: Report<'a>,
  ) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    match (state, report) {
      (State::Checking, Report::Checked(checked)) => {
        let (next, effect) = match checked.failed.as_slice() {
          [] => (State::Finished(Ok(())), None),
          [_, ..] => (State::Restoring, Some(Effect::Restore(checked))),
        };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      (State::Restoring, Report::Restored(failed)) => {
        let (next, effect) = { (State::Finished(Err(Unapplied::Restore(failed))), None) };
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
      split_rest => Self::handle_continued_2(split_rest.0, split_rest.1),
    }
  }

  fn handle_continued_2(
    state: State,
    report: Report<'a>,
  ) -> Result<SingleTransition<State, Effect<'a>>, Never> {
    match (state, report) {
      (unchanged, _) => {
        let (next, effect) = (unchanged, None);
        Ok(SingleTransition {
          state: next,
          effect,
        })
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reload_and_start_precede_verification() {
    let Ok(first) = Startup::initialize(&(), None);
    assert!(matches!(first.effect, Some(Effect::Reload)));
    let Ok(start) = Startup::handle(first.state, Report::ReloadAttempted);
    assert!(matches!(start.effect, Some(Effect::Start)));
    let Ok(check) = Startup::handle(start.state, Report::Started(Vec::new()));
    assert!(matches!(check.effect, Some(Effect::Check(_))));
    let Ok(done) = Startup::handle(
      check.state,
      Report::Checked(Checked {
        attempted: Vec::new(),
        failed: Vec::new(),
      }),
    );
    assert!(matches!(done.state, State::Finished(Ok(()))));
    assert!(done.effect.is_none());
  }

  #[test]
  fn failed_verification_restores_every_attempted_unit() {
    let idle = "console-idle.service".to_owned();
    let light = "console-light.service".to_owned();
    let Ok(first) = Startup::initialize(&(), None);
    let mut restored = None;
    let done = Startup::run_effects(
      first,
      4,
      &mut restored,
      |restored_units, effect| match effect {
        Effect::Reload => Report::ReloadAttempted,
        Effect::Start => Report::Started(vec![&idle, &light]),
        Effect::Check(attempted) => Report::Checked(Checked {
          attempted,
          failed: vec![idle.clone()],
        }),
        Effect::Restore(checked) => {
          *restored_units = Some(checked.attempted);

          Report::Restored(checked.failed)
        }
      },
    );

    assert_eq!(restored, Some(vec![&idle, &light]));
    assert!(
      matches!(done, Ok(State::Finished(Err(Unapplied::Restore(failed))))
      if failed.as_slice() == [idle.as_str()])
    );
  }
}
