//! An extension preserves the first saved settings. Only a successful
//! acquisition creates a restoration obligation. The driver serializes
//! requests and supplies the immediate reply before accepting another press.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Default)]
pub(super) enum Lifetime<Time, Saved> {
  #[default]
  Idle,
  Applying(Time),
  Active {
    until: Time,
    previous: Saved,
  },
}

pub(super) enum Request<Time, Saved> {
  BoostUntil(Time),
  Applied(Option<Saved>),
  Settle(Time),
}

pub(super) enum Work<Saved> {
  Apply,
  Restore(Saved),
}

impl<Saved> EffectDependencies for Work<Saved> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem])
  }
}

/// Owner = input controller holds one set of original processor hints
/// Lifetime = 750 milliseconds from the last accepted press, checked at settlement
/// Cost = 1 effect per turn with at most one saved value per changed processor
/// Failure = stay idle if the driver cannot record and apply any changes
/// Recovery = the driver restores the on-disk hints before accepting presses
/// Late events = accept a synchronous reply only while applying a boost
/// Authorize Initialize by controller -> none
/// Authorize BoostUntil by controller -> Apply
/// Authorize Applied by local processor provider -> none
/// Authorize Settle by controller -> Restore
impl<Time: Ord, Saved> SingleEffectMachine for Lifetime<Time, Saved> {
  type Input = ();
  type State = Self;
  type Request = Request<Time, Saved>;
  type Effect = Work<Saved>;

  fn initialize(
    (): &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: previous.unwrap_or_default(),
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Self::Effect>, Never> {
    let (state, effect) = match (state, request) {
      (Self::Idle, Request::BoostUntil(until)) => (Self::Applying(until), Some(Work::Apply)),
      (Self::Applying(until), Request::Applied(Some(previous)))
      | (Self::Active { previous, .. }, Request::BoostUntil(until)) => {
        (Self::Active { until, previous }, None)
      }
      (Self::Applying(_), Request::Applied(None)) => (Self::Idle, None),
      (Self::Active { until, previous }, Request::Settle(now)) if now >= until => {
        (Self::Idle, Some(Work::Restore(previous)))
      }
      (state, _) => (state, None),
    };
    Ok(SingleTransition { state, effect })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failed_start_can_retry_and_an_extension_restores_the_original_once() {
    let mut state = Lifetime::default();
    let Ok(first) = Lifetime::apply_to(&mut state, Request::BoostUntil(2));
    assert!(matches!(first, Some(Work::Apply)));
    let Ok(failed) = Lifetime::apply_to(&mut state, Request::Applied(None));
    assert!(failed.is_none());
    assert!(matches!(state, Lifetime::Idle));
    let Ok(retry) = Lifetime::apply_to(&mut state, Request::BoostUntil(3));
    assert!(matches!(retry, Some(Work::Apply)));
    for request in [
      Request::Applied(Some("original")),
      Request::BoostUntil(5),
      Request::Settle(3),
    ] {
      let Ok(work) = Lifetime::apply_to(&mut state, request);
      assert!(work.is_none());
    }
    let Ok(restore) = Lifetime::apply_to(&mut state, Request::Settle(5));
    assert!(matches!(restore, Some(Work::Restore("original"))));
    let Ok(again) = Lifetime::apply_to(&mut state, Request::Settle(6));
    assert!(again.is_none());
  }
}
