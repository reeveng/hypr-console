//! Report the first observation and each change since the preceding one.
//! Seed with `Current(key)` when the initial value is already known.
//! `Current(None)` is a known absence, distinct from `Unknown`.
//!
//! The key is committed before the parent sees [`Changed`]. Read the new
//! key from the state. For a write that can fail, use
//! `confirmed::Confirmed` to wait for acknowledgement.

use console_core_state_machine_contract::Fit;
use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Distinct<Key> {
  #[default]
  Unknown,
  Current(Key),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<Key> {
  Observe(Key),
  Invalidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changed;

impl EffectDependencies for Changed {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

impl<Key: PartialEq> Distinct<Key> {
  #[doc = "Commit an observation and borrow the key only when it changed."]
  pub fn changed(&mut self, key: Key) -> Result<Option<&Key>, Never> {
    let Ok(effect) = Self::apply_to(self, Request::Observe(key));

    Ok(match (effect, self) {
      (Some(Changed), Self::Current(current)) => Some(current),
      (None, Self::Unknown | Self::Current(_)) | (Some(Changed), Self::Unknown) => None,
    })
  }

  pub fn invalidate(&mut self) -> Result<(), Never> {
    let Ok(_silent) = Self::apply_to(self, Request::Invalidate);
    Ok(())
  }
}

#[doc = "Owner = The observer owns the last comparison key."]
#[doc = "Lifetime = 1 observation stream until invalidated or dropped"]
#[doc = "Cost = 1 key comparison and at most one change notification per observation"]
#[doc = "Failure = An identical key leaves the notification stream quiet."]
#[doc = "Recovery = Restore a key for the same source or invalidate before changing sources."]
#[doc = "Late events = The driver serializes observations and this machine accepts no replies."]
#[doc = "Authorize Initialize by observer -> none"]
#[doc = "Authorize Observe by source driver -> Changed"]
#[doc = "Authorize Invalidate by observer -> none"]
impl<Key: PartialEq> SingleEffectMachine for Distinct<Key> {
  type Input = ();
  type State = Self;
  type Request = Request<Key>;
  type Effect = Changed;

  #[doc = "Resume within the same observation stream. Pass `None` for a new source."]
  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Changed>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Unknown,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    state: Self,
    request: Self::Request,
  ) -> Result<SingleTransition<Self, Changed>, Never> {
    let (next, effect) = match request {
      Request::Invalidate => (Self::Unknown, None),
      Request::Observe(key) => {
        let next = Self::Current(key);
        let Ok(fit) = Fit::between(&state, &next);
        let changed = match fit {
          Fit::Same => None,
          Fit::Different => Some(Changed),
        };

        (next, changed)
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}
