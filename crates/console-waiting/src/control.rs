//! A cancellable wait driven by observations from an injected monotonic clock.
//!
//! Cancellation is observed before a probe and after it returns. An ongoing
//! probe or pause owns the thread until it returns. Pauses are capped by the
//! deadline and by the configured polling interval.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use core::num::NonZeroU64;
use core::sync::atomic::{AtomicBool, Ordering};

use console_core_iteration::Endless;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::clock::Clock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Deadline(Duration);

impl Deadline {
  pub fn after(clock: &impl Clock, duration: Duration) -> Result<Self, Never> {
    let Ok(now) = clock.elapsed();

    Ok(Self(now.within_limits_add(duration)))
  }

  pub fn remaining(self, clock: &impl Clock) -> Result<Duration, Never> {
    let Ok(now) = clock.elapsed();

    Ok(self.0.within_limits_subtract(now))
  }
}

#[derive(Default)]
pub struct Cancellation(AtomicBool);

impl Cancellation {
  pub fn cancel(&self) -> Result<(), Never> {
    self.0.store(true, Ordering::SeqCst);

    Ok(())
  }
}

#[derive(Clone, Copy)]
pub struct Plan {
  pub deadline: Deadline,
  pub poll_interval_millis: NonZeroU64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
  Found(T),
  Expired,
  Cancelled,
}

enum Status {
  Ready(Duration),
  Expired,
  Cancelled,
}

enum Awaited<T, E> {
  Waiting(Plan),
  Finished(Result<Outcome<T>, E>),
}

enum Observation<T, E> {
  Before(Status),
  After(Status, Result<Option<T>, E>),
}

enum Effect {
  Observe,
  Probe,
  Pause(Duration),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Clock])
  }
}

struct Wait<T, E>(core::marker::PhantomData<(T, E)>);

#[doc = "Owner = Caller waiting on a cancellable probe"]
#[doc = "Lifetime = 1 wait through its deadline or cancellation"]
#[doc = "Cost = 1 clock check, probe or bounded pause per turn"]
#[doc = "Failure = A probe error ends the wait unless cancellation or expiry won the race."]
#[doc = "Recovery = Start a fresh wait with a new deadline."]
#[doc = "Late events = Finished waits discard observations. Both sides of a probe check cancellation and expiry."]
#[doc = "Authorize Initialize by wait caller -> Observe"]
#[doc = "Authorize Before by deadline observer -> Probe"]
#[doc = "Authorize After by probe and deadline observer -> Pause"]
impl<T, E> SingleEffectMachine for Wait<T, E> {
  type Input = Plan;
  type State = Awaited<T, E>;
  type Request = Observation<T, E>;
  type Effect = Effect;

  fn initialize(
    plan: &Plan,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Effect>, Never> {
    Ok(SingleTransition {
      state: Awaited::Waiting(*plan),
      effect: Some(Effect::Observe),
    })
  }

  fn handle(
    state: Self::State,
    observation: Self::Request,
  ) -> Result<SingleTransition<Self::State, Effect>, Never> {
    let (next, effect) = match (state, observation) {
      (done @ Awaited::Finished(_), _) => (done, None),
      (
        Awaited::Waiting(_),
        Observation::Before(Status::Cancelled) | Observation::After(Status::Cancelled, _),
      ) => (Awaited::Finished(Ok(Outcome::Cancelled)), None),
      (
        Awaited::Waiting(_),
        Observation::Before(Status::Expired) | Observation::After(Status::Expired, _),
      ) => (Awaited::Finished(Ok(Outcome::Expired)), None),
      (waiting @ Awaited::Waiting(_), Observation::Before(Status::Ready(_))) => {
        (waiting, Some(Effect::Probe))
      }
      (Awaited::Waiting(plan), Observation::After(Status::Ready(remaining), answer)) => {
        let Ok(reply) = plan.probed(remaining, answer);
        reply
      }
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Plan {
  fn probed<T, E>(
    self,
    remaining: Duration,
    answer: Result<Option<T>, E>,
  ) -> Result<(Awaited<T, E>, Option<Effect>), Never> {
    Ok(match answer {
      Ok(Some(value)) => (Awaited::Finished(Ok(Outcome::Found(value))), None),
      Err(fault) => (Awaited::Finished(Err(fault)), None),
      Ok(None) => {
        let interval = Duration::from_millis(self.poll_interval_millis.get());
        (
          Awaited::Waiting(self),
          Some(Effect::Pause(remaining.min(interval))),
        )
      }
    })
  }
}

fn status(
  clock: &impl Clock,
  deadline: Deadline,
  cancellation: &Cancellation,
) -> Result<Status, Never> {
  let Ok(remaining) = deadline.remaining(clock);
  Ok(
    match (
      cancellation.0.load(Ordering::SeqCst).then_some(()),
      remaining.is_zero().then_some(()),
    ) {
      (Some(()), _) => Status::Cancelled,
      (None, Some(())) => Status::Expired,
      (None, None) => Status::Ready(remaining),
    },
  )
}

pub fn until_some<C, M, T, E>(
  clock: &mut C,
  plan: Plan,
  cancellation: &Cancellation,
  handed: &mut M,
  look: impl Fn(&mut M) -> Result<Option<T>, E>,
) -> Result<Outcome<T>, E>
where
  C: Clock,
{
  let ended = crate::drive::<Wait<T, E>, _, _>(&plan, clock, handed, |timer, subject, effect| {
    match effect {
      Effect::Observe => {}
      Effect::Pause(gap) => {
        let Ok(()) = timer.pause(gap);
      }
      Effect::Probe => {
        let answer = look(subject);
        let Ok(observed) = status(timer, plan.deadline, cancellation);
        return Observation::After(observed, answer);
      }
    }

    let Ok(observed) = status(timer, plan.deadline, cancellation);
    Observation::Before(observed)
  });

  match ended {
    Ok(Awaited::Finished(result)) => result,
    Ok(Awaited::Waiting(_)) | Err(Endless) => Ok(Outcome::Expired),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::clock::TestClock;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn the_final_pause_stops_at_the_deadline() -> Result<(), Never> {
    let mut clock = TestClock::default();
    let cancel = Cancellation::default();
    let deadline = Deadline::after(&clock, Duration::from_millis(12))?;
    let poll_interval_millis = NonZeroU64::MIN.within_limits_add(9);
    let plan = Plan {
      deadline,
      poll_interval_millis,
    };

    let answer = until_some(&mut clock, plan, &cancel, &mut (), |_| Ok(None::<()>))?;

    assert_eq!(answer, Outcome::Expired);
    assert_eq!(
      clock.paused,
      [Duration::from_millis(10), Duration::from_millis(2)]
    );
    Ok(())
  }

  #[test]
  fn an_expired_wait_ignores_a_late_probe_and_requests_nothing_else() {
    let plan = Plan {
      deadline: Deadline(Duration::from_secs(1)),
      poll_interval_millis: NonZeroU64::MIN,
    };
    let Ok(expired) = Wait::<u8, Never>::handle(
      Awaited::Waiting(plan),
      Observation::After(Status::Expired, Ok(Some(1))),
    );
    assert!(matches!(
      expired.state,
      Awaited::Finished(Ok(Outcome::Expired))
    ));
    assert!(expired.effect.is_none());
    let Ok(late) = Wait::handle(
      expired.state,
      Observation::After(Status::Ready(Duration::from_secs(1)), Ok(Some(2))),
    );
    assert!(matches!(
      late.state,
      Awaited::Finished(Ok(Outcome::Expired))
    ));
    assert!(late.effect.is_none());
  }

  #[test]
  fn a_completion_after_cancel_does_not_become_the_result() -> Result<(), Never> {
    let mut clock = TestClock::default();
    let cancel = Cancellation::default();
    let deadline = Deadline::after(&clock, Duration::from_secs(1))?;
    let plan = Plan {
      deadline,
      poll_interval_millis: NonZeroU64::MIN,
    };

    let answer = until_some(&mut clock, plan, &cancel, &mut (), |_| {
      let Ok(()) = cancel.cancel();

      Ok(Some(42))
    })?;

    assert_eq!(answer, Outcome::Cancelled);
    assert!(clock.paused.is_empty());
    Ok(())
  }
}
