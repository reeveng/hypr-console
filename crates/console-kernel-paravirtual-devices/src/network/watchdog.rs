//! A transmit deadline follows the outstanding descriptor across wakeups.
//! Time is sampled by the host, independently of device progress.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

const STALL_TICKS: u64 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Watchdog {
  #[default]
  Idle,
  Waiting {
    index: u16,
    since: u64,
  },
}

pub struct Sample {
  pub pending: Option<u16>,
  pub tick: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stalled;

impl EffectDependencies for Stalled {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

#[doc = "Owner = The adapter tracks one outstanding transmit descriptor."]
#[doc = "Lifetime = 32 ticks from the first observation of the same pending index"]
#[doc = "Cost = 1 index and elapsed time comparison per wake"]
#[doc = "Failure = A stalled descriptor stays charged to the adapter pending device reset."]
#[doc = "Recovery = A cleared pending slot returns to idle and another index starts its own deadline."]
#[doc = "Late events = A backwards clock sample cannot extend the recorded start or signal expiry."]
#[doc = "Authorize Initialize by transmit driver -> none"]
#[doc = "Authorize Sample by transmit driver reading its current ring and clock -> Stalled"]
impl SingleEffectMachine for Watchdog {
  type Input = ();
  type State = Self;
  type Request = Sample;
  type Effect = Stalled;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Stalled>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Idle,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    state: Self,
    Sample { pending, tick }: Sample,
  ) -> Result<SingleTransition<Self, Stalled>, Never> {
    let (next, effect) = match (state, pending) {
      (Self::Idle | Self::Waiting { .. }, None) => (Self::Idle, None),
      (Self::Idle, Some(index)) => (Self::Waiting { index, since: tick }, None),
      (Self::Waiting { index, since }, Some(current)) => match current.wrapping_sub(index) {
        0 => match tick.within_limits_subtract(since) {
          STALL_TICKS.. => (state, Some(Stalled)),
          _ => (state, None),
        },
        1.. => (
          Self::Waiting {
            index: current,
            since: tick,
          },
          None,
        ),
      },
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}
