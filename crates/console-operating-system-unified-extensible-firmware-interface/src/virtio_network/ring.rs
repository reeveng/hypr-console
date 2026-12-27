//! At most one outstanding buffer per direction. A ring belongs to just one
//! device instance. The 16-bit index may wrap within that instance.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_never::Never;

pub(super) const SIZE: u16 = 256;
pub(super) const HEADER: u32 = 10;
pub(super) const MTU: u32 = 1514;
pub(super) const CAPACITY: u32 = HEADER + MTU;

#[derive(Clone, Copy)]
pub(super) enum Direction {
  Receive,
  Transmit,
}

impl Direction {
  pub(super) fn number(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Receive => 0,
      Self::Transmit => 1,
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Invalid;

#[derive(Default)]
pub(super) struct Ring {
  consumed: u16,
  outstanding: Option<u16>,
}

impl Ring {
  pub(super) fn pending(&self) -> Result<Option<u16>, Never> {
    Ok(self.outstanding)
  }

  pub(super) fn post(&mut self) -> Result<u16, Invalid> {
    self.outstanding.is_none().then_some(()).ok_or(Invalid)?;
    let next = self.consumed.wrapping_add(1);
    self.outstanding = Some(next);
    Ok(next)
  }

  pub(super) fn entry(&self, produced: u16) -> Result<Option<u16>, Invalid> {
    match (
      produced == self.consumed,
      Some(produced) == self.outstanding,
    ) {
      (true, _) => Ok(None),
      (false, true) => Ok(Some(self.consumed.rem_euclid(SIZE))),
      (false, false) => Err(Invalid),
    }
  }

  pub(super) fn complete(
    &mut self,
    direction: Direction,
    produced: u16,
    (head, length): (u32, u32),
  ) -> Result<(), Invalid> {
    (self.outstanding == Some(produced))
      .then_some(())
      .ok_or(Invalid)?;

    match (head, direction, length) {
      (0, Direction::Receive, 24..=CAPACITY) | (0, Direction::Transmit, 0) => {
        self.outstanding = None;
        self.consumed = produced;
        Ok(())
      }
      _ => Err(Invalid),
    }
  }
}

#[derive(Default)]
pub(super) struct Watchdog {
  waiting: Option<(u16, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stalled;

impl Watchdog {
  pub(super) fn observe(&mut self, pending: Option<u16>, now: u64) -> Result<(), Stalled> {
    let first = self
      .waiting
      .reject(|(previous, _)| Some(*previous) != pending);

    match (pending, first) {
      (Some(_), Some((_, start))) => (now.within_limits_subtract(start) < 32)
        .then_some(())
        .ok_or(Stalled)?,
      (Some(id), None) => self.waiting = Some((id, now)),
      (None, _) => self.waiting = None,
    }

    Ok(())
  }
}
