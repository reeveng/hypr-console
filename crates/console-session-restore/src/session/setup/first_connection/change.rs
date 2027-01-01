//! A preferred mode is accepted only after verification. Restore the previous
//! mode when needed, while the same set of displays is still connected.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use super::{Live, OutputScale};
use crate::SetupFailure;
use crate::Unresumed;

pub(super) struct ModeChange;

pub(super) enum State {
  Applying,
  Verifying,
  Restoring,
  VerifyingRestore,
  Finished(Result<Option<Live>, Unresumed>),
}

pub(super) enum Reply {
  Applied(Result<OutputScale, Unresumed>),
  Ready(Result<Option<Live>, Unresumed>),
}

pub(super) enum Effect {
  ApplyPreferred,
  VerifyPreferred(OutputScale),
  Restore(Option<Unresumed>),
  VerifyRestore(OutputScale),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ApplyPreferred | Self::Restore(Some(_)) => &[Service::Compositor, Service::Console],
      Self::Restore(None) => &[Service::Compositor],
      Self::VerifyPreferred(_) | Self::VerifyRestore(_) => &[Service::Compositor, Service::Clock],
    })
  }
}

#[doc = "Owner = one connection attempt owns the saved and preferred modes"]
#[doc = "Lifetime = 1 turn per mode reply"]
#[doc = "Cost = 1 compositor operation per turn"]
#[doc = "Failure = restore the saved mode when verification fails"]
#[doc = "Recovery = verify restoration before finishing"]
#[doc = "Late events = handle only replies expected by the current phase"]
#[doc = "Authorize Initialize by session driver -> ApplyPreferred"]
#[doc = "Authorize Applied by compositor -> VerifyPreferred, VerifyRestore"]
#[doc = "Authorize Ready by mode verifier -> Restore"]
impl SingleEffectMachine for ModeChange {
  type Input = ();
  type State = State;
  type Request = Reply;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<State>) -> Result<SingleTransition<State, Effect>, Never> {
    Ok(SingleTransition {
      state: State::Applying,
      effect: Some(Effect::ApplyPreferred),
    })
  }

  fn handle(state: State, reply: Reply) -> Result<SingleTransition<State, Effect>, Never> {
    match (state, reply) {
      (State::Applying, Reply::Applied(result)) => applied(result),
      (State::Verifying, Reply::Ready(result)) => verified(result),
      (State::Restoring, Reply::Applied(result)) => restored(result),
      (State::VerifyingRestore, Reply::Ready(result)) => verified_restore(result),
      (unchanged, _) => Ok(SingleTransition {
        state: unchanged,
        effect: None,
      }),
    }
  }
}

fn applied(
  result: Result<OutputScale, Unresumed>,
) -> Result<SingleTransition<State, Effect>, Never> {
  match result {
    Ok(scale) => Ok(SingleTransition {
      state: State::Verifying,
      effect: Some(Effect::VerifyPreferred(scale)),
    }),
    Err(fault) => recover(Some(fault)),
  }
}

fn verified(
  result: Result<Option<Live>, Unresumed>,
) -> Result<SingleTransition<State, Effect>, Never> {
  match result {
    Ok(Some(live)) => finished(Ok(Some(live))),
    Ok(None) => recover(None),
    Err(fault) => recover(Some(fault)),
  }
}

fn recover(failure: Option<Unresumed>) -> Result<SingleTransition<State, Effect>, Never> {
  match failure {
    Some(fault @ Unresumed::Setup(SetupFailure::DisplaysChanged)) => finished(Err(fault)),
    other @ (Some(_) | None) => Ok(SingleTransition {
      state: State::Restoring,
      effect: Some(Effect::Restore(other)),
    }),
  }
}

fn restored(
  result: Result<OutputScale, Unresumed>,
) -> Result<SingleTransition<State, Effect>, Never> {
  match result {
    Ok(scale) => Ok(SingleTransition {
      state: State::VerifyingRestore,
      effect: Some(Effect::VerifyRestore(scale)),
    }),
    Err(fault) => finished(Err(fault)),
  }
}

fn verified_restore(
  result: Result<Option<Live>, Unresumed>,
) -> Result<SingleTransition<State, Effect>, Never> {
  match result {
    Err(fault) => finished(Err(fault)),
    Ok(Some(_)) => finished(Ok(None)),
    Ok(None) => finished(Err(Unresumed::Setup(SetupFailure::ApplyingSetup(
      "could not restore the display's original mode".to_owned(),
    )))),
  }
}

fn finished(
  result: Result<Option<Live>, Unresumed>,
) -> Result<SingleTransition<State, Effect>, Never> {
  Ok(SingleTransition {
    state: State::Finished(result),
    effect: None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_timeout_restores_and_verifies_the_original_mode() {
    let Ok(started) = ModeChange::initialize(&(), None);
    assert!(matches!(started.effect, Some(Effect::ApplyPreferred)));
    let Ok(applied) = ModeChange::handle(started.state, Reply::Applied(Ok(OutputScale(1.25))));
    assert!(matches!(
      applied.effect,
      Some(Effect::VerifyPreferred(OutputScale(1.25)))
    ));
    let Ok(timed_out) = ModeChange::handle(applied.state, Reply::Ready(Ok(None)));
    assert!(matches!(timed_out.effect, Some(Effect::Restore(None))));
    let Ok(restored) = ModeChange::handle(timed_out.state, Reply::Applied(Ok(OutputScale(1.0))));
    assert!(matches!(
      restored.effect,
      Some(Effect::VerifyRestore(OutputScale(1.0)))
    ));
    let Ok(live) = Live::from_outputs(Vec::new());
    let Ok(confirmed) = ModeChange::handle(restored.state, Reply::Ready(Ok(Some(live))));
    assert!(matches!(confirmed.state, State::Finished(Ok(None))));
    assert!(confirmed.effect.is_none());
  }

  #[test]
  fn a_changed_display_set_stops_the_transaction_before_rollback() {
    let Ok(applied) = ModeChange::handle(State::Applying, Reply::Applied(Ok(OutputScale(1.25))));
    let Ok(changed) = ModeChange::handle(
      applied.state,
      Reply::Ready(Err(Unresumed::Setup(SetupFailure::DisplaysChanged))),
    );
    assert!(matches!(
      changed.state,
      State::Finished(Err(Unresumed::Setup(SetupFailure::DisplaysChanged)))
    ));
    assert!(changed.effect.is_none());
  }
}
