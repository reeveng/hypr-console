//! One monotonic deadline per grant. Each arm retires its previous operation identifier.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect::deadline::{Deadline, Request, update};
use console_core_effect::portable::{Effect, EffectDependencies, Never, Service};
use console_core_time::Duration;
use console_program_contract::services::{Clock, identity::Operation, kernel::Fault};
use core::cmp::Ordering;

#[derive(Clone, Copy)]
struct Expired(Operation);

impl EffectDependencies for Expired {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[derive(Default)]
pub struct Timer {
  now: Duration,
  serial: u128,
  deadline: Deadline<Duration, Expired>,
}

impl Timer {
  fn active(&self) -> Result<(), Fault> {
    match self.deadline {
      Deadline::Idle | Deadline::Armed { .. } => Ok(()),
      Deadline::Stopped => Err(Fault::Closed),
    }
  }

  #[doc = "The grant owner retires the alarm and refuses subsequent requests on this grant."]
  pub fn revoke(&mut self) -> Result<(), Never> {
    let Ok(_discarded) = update(Request::Stop).run(&mut self.deadline);
    Ok(())
  }

  pub fn advance(&mut self, now: Duration) -> Result<Option<Operation>, Fault> {
    self.active()?;

    match now.cmp(&self.now) {
      Ordering::Less => return Err(Fault::Stale),
      Ordering::Equal | Ordering::Greater => self.now = now,
    }

    let Ok(fired) = update(Request::Poll(now)).run(&mut self.deadline);
    Ok(fired.map(|alarm| alarm.0))
  }
}

impl Clock for Timer {
  type Error = Fault;

  fn schedule(&mut self, after: Duration) -> Result<Operation, Fault> {
    self.active()?;
    let at = self.now.checked_add(after).ok_or(Fault::OutOfRange)?;
    let next = self.serial.checked_add(1).ok_or(Fault::Exhausted)?;
    let operation = Operation(next);
    let work = Expired(operation);
    let Ok(_armed) = update(Request::Arm { at, work }).run(&mut self.deadline);
    self.serial = next;
    Ok(operation)
  }

  fn cancel_deadline(&mut self, deadline: Operation) -> Result<(), Fault> {
    let armed = match self.deadline {
      Deadline::Stopped => return Err(Fault::Closed),
      Deadline::Idle => return Err(Fault::Stale),
      Deadline::Armed { work, .. } => work.0,
    };
    (armed == deadline).then_some(()).ok_or(Fault::Stale)?;
    let Ok(_cancelled) = update(Request::Cancel).run(&mut self.deadline);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_effect::deadline::{cancel_deadline, schedule};

  #[test]
  fn refusal_preserves_the_previous_alarm_and_revocation_blocks_queued_requests()
  -> Result<(), Fault> {
    let mut timer = Timer::default();
    let now = Duration::from_secs(1);
    let initial = schedule(now).run(&mut timer)?;
    assert_eq!(timer.advance(now), Ok(Some(initial)));
    let next = timer.schedule(now)?;
    assert_eq!(timer.schedule(Duration::MAX), Err(Fault::OutOfRange));
    assert_eq!(timer.advance(Duration::from_secs(2)), Ok(Some(next)));
    let live = timer.schedule(now)?;
    let late_cancel = cancel_deadline(live);
    let late_arm = schedule(Duration::ZERO);
    let Ok(()) = timer.revoke();
    assert_eq!(late_cancel.run(&mut timer), Err(Fault::Closed));
    assert_eq!(late_arm.run(&mut timer), Err(Fault::Closed));
    assert_eq!(timer.advance(Duration::MAX), Err(Fault::Closed));
    assert_eq!(timer.revoke(), Ok(()));
    Ok(())
  }

  #[test]
  fn the_last_alarm_can_fire_after_identifier_exhaustion() -> Result<(), Fault> {
    let serial = u128::MAX.checked_sub(1).ok_or(Fault::Exhausted)?;
    let mut timer = Timer {
      serial,
      ..Timer::default()
    };
    let final_alarm = timer.schedule(Duration::ZERO)?;
    assert_eq!(timer.schedule(Duration::ZERO), Err(Fault::Exhausted));
    assert_eq!(timer.advance(Duration::ZERO), Ok(Some(final_alarm)));
    assert_eq!(timer.advance(Duration::ZERO), Ok(None));
    Ok(())
  }

  #[test]
  fn cancellation_is_silent_and_still_permits_a_new_alarm() -> Result<(), Fault> {
    let mut timer = Timer::default();
    let alarm = timer.schedule(Duration::ZERO)?;
    cancel_deadline(alarm).run(&mut timer)?;
    assert_eq!(timer.advance(Duration::ZERO), Ok(None));
    let second = timer.schedule(Duration::ZERO)?;
    assert_ne!(alarm, second);
    assert_eq!(timer.advance(Duration::ZERO), Ok(Some(second)));
    Ok(())
  }

  #[test]
  fn a_replaced_deadline_cannot_fire_or_cancel_its_successor() -> Result<(), Fault> {
    let mut timer = Timer::default();
    let first = timer.schedule(Duration::from_secs(2))?;
    let latest = timer.schedule(Duration::from_secs(3))?;
    assert_eq!(timer.cancel_deadline(first), Err(Fault::Stale));
    assert_eq!(timer.advance(Duration::from_secs(2)), Ok(None));
    assert_eq!(timer.advance(Duration::ZERO), Err(Fault::Stale));
    assert_eq!(timer.advance(Duration::from_secs(3)), Ok(Some(latest)));
    assert_eq!(timer.advance(Duration::from_secs(3)), Ok(None));
    assert_eq!(timer.cancel_deadline(latest), Err(Fault::Stale));
    Ok(())
  }
}
