//! One monotonic deadline per grant. Each arm retires its previous operation identifier.

#![no_std]
#![forbid(unsafe_code)]

use console_core_time::Duration;
use console_program_contract::services::{Clock, identity::Operation, kernel::Fault};
use core::cmp::Ordering;

#[derive(Default)]
pub struct Timer {
  now: Duration,
  serial: u128,
  due: Option<Duration>,
}

impl Timer {
  pub fn advance(&mut self, now: Duration) -> Result<Option<Operation>, Fault> {
    match now.cmp(&self.now) {
      Ordering::Less => return Err(Fault::Stale),
      Ordering::Equal | Ordering::Greater => self.now = now,
    }

    let fired = self.due.take_if(|deadline| *deadline <= now);
    Ok(fired.map(|_| Operation(self.serial)))
  }
}

impl Clock for Timer {
  type Error = Fault;

  fn schedule(&mut self, after: Duration) -> Result<Operation, Fault> {
    let deadline = self.now.checked_add(after).ok_or(Fault::OutOfRange)?;
    let next = self.serial.checked_add(1).ok_or(Fault::Exhausted)?;
    self.serial = next;
    self.due = Some(deadline);
    Ok(Operation(self.serial))
  }

  fn cancel_deadline(&mut self, deadline: Operation) -> Result<(), Fault> {
    let active = self.due.take_if(|_| self.serial == deadline.0);
    active.map(|_| ()).ok_or(Fault::Stale)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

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
