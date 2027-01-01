//! A countdown belongs to one raise. Closing or replacing it drops the clock.

use std::cmp::Ordering;
use console_operating_system_waiting::clock::Instant;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, ElapsedTime};

use super::Expiry;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Countdown {
  Inactive,
  AwaitingStart(Duration),
  Running(Instant),
  Paused(Duration),
}

pub(super) enum Request {
  Start(Instant),
  Pause(Instant),
  Run(Instant),
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Expired;

impl EffectDependencies for Expired {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

type Turn = SingleTransition<Countdown, Expired>;

#[doc = "Owner = each notification owns its expiry deadline"]
#[doc = "Lifetime = 1 turn per clock sample"]
#[doc = "Cost = 1 expiry per poll"]
#[doc = "Failure = disable an unrepresentable start deadline"]
#[doc = "Recovery = arm a fresh countdown for a new notification"]
#[doc = "Late events = inactive timers ignore later polls"]
#[doc = "Authorize Initialize by delivery -> none"]
#[doc = "Authorize Pause by hover handler -> none"]
#[doc = "Authorize Run by clock driver -> Expired"]
#[doc = "Authorize Start by delivery -> none"]
impl SingleEffectMachine for Countdown {
  type State = Self;
  type Input = Expiry;
  type Request = Request;
  type Effect = Expired;

  fn initialize(expiry: &Expiry, _: Option<Self>) -> Result<Turn, Never> {
    let Ok(state) = Self::for_expiry(*expiry);
    Ok(Turn {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Start(now) => state.start(now),
      Request::Pause(now) => state.pause(now),
      Request::Run(now) => state.run(now),
    }
  }
}

impl Countdown {
  fn silent(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn start(self, now: Instant) -> Result<Turn, Never> {
    match self {
      Self::AwaitingStart(length) => match now.checked_add(length) {
        Some(until) => Self::Running(until).silent(),
        None => Self::Inactive.silent(),
      },
      Self::Inactive | Self::Running(_) | Self::Paused(_) => self.silent(),
    }
  }

  fn pause(self, now: Instant) -> Result<Turn, Never> {
    match self {
      Self::Running(until) => Self::Paused(until.time_since_or_zero(now)).silent(),
      Self::Inactive | Self::AwaitingStart(_) | Self::Paused(_) => self.silent(),
    }
  }

  fn run(self, now: Instant) -> Result<Turn, Never> {
    match self {
      Self::Running(until) => Self::poll(until, now),
      Self::Paused(left) => match now.checked_add(left) {
        Some(until) => Self::poll(until, now),
        None => Self::poll(now, now),
      },
      Self::Inactive | Self::AwaitingStart(_) => self.silent(),
    }
  }

  pub(super) fn for_expiry(expiry: Expiry) -> Result<Self, Never> {
    Ok(match expiry {
      Expiry::Stays => Self::Inactive,
      Expiry::Milliseconds(ms) => Self::AwaitingStart(Duration::from_millis(u64::from(ms))),
    })
  }

  pub(super) fn due(self) -> Result<Option<Instant>, Never> {
    Ok(match self {
      Self::Running(until) => Some(until),
      Self::Inactive | Self::AwaitingStart(_) | Self::Paused(_) => None,
    })
  }

  fn poll(until: Instant, now: Instant) -> Result<Turn, Never> {
    Ok(match now.cmp(&until) {
      Ordering::Less => Turn {
        state: Self::Running(until),
        effect: None,
      },
      Ordering::Equal | Ordering::Greater => Turn {
        state: Self::Inactive,
        effect: Some(Expired),
      },
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Countdown::{AwaitingStart, Inactive, Paused, Running};

  #[test]
  fn every_phase_handles_a_start_pause_and_poll_at_the_deadline() -> Result<(), &'static str> {
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let length = Duration::from_secs(2);
    let later = now.checked_add(length).ok_or("clock range")?;
    let pending = AwaitingStart(length);
    let due = Running(now);
    let frozen = Paused(length);
    let done = Paused(Duration::ZERO);
    let running = Running(later);

    for (before, started, paused, polled, effect) in [
      (Inactive, Inactive, Inactive, Inactive, None),
      (pending, running, pending, pending, None),
      (running, running, frozen, running, None),
      (due, due, done, Inactive, Some(Expired)),
      (frozen, frozen, frozen, running, None),
      (done, done, done, Inactive, Some(Expired)),
    ] {
      for (request, state, expected) in [
        (Request::Start(now), started, None),
        (Request::Pause(now), paused, None),
        (Request::Run(now), polled, effect),
      ] {
        assert_eq!(
          Countdown::handle(before, request),
          Ok(Turn {
            state,
            effect: expected
          }),
          "from {before:?}"
        );
      }
    }

    Ok(())
  }
}
