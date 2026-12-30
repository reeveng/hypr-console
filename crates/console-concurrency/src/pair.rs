//! Completion tracking for two independent operations in one batch.

use core::convert::Infallible;
use core::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
  First,
  Second,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completions {
  Waiting,
  First,
  Second,
  Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateCompletion;

impl Completions {
  pub fn record(self, slot: Slot) -> Result<Self, DuplicateCompletion> {
    match (self, slot) {
      (Self::Waiting, Slot::First) => Ok(Self::First),
      (Self::Waiting, Slot::Second) => Ok(Self::Second),
      (Self::First, Slot::Second) | (Self::Second, Slot::First) => Ok(Self::Both),
      (Self::First, Slot::First)
      | (Self::Second, Slot::Second)
      | (Self::Both, Slot::First | Slot::Second) => Err(DuplicateCompletion),
    }
  }
}

const FIRST_SIGNAL: u8 = 0b01;
const SECOND_SIGNAL: u8 = 0b10;

#[doc = "A latch for independent producers that can signal before or during a wait."]
#[doc = "One consumer drains both signals together. Repeated signals coalesce."]
#[derive(Default)]
pub struct Pending {
  signals: AtomicU8,
}

impl Pending {
  pub fn signal(&self, slot: Slot) -> Result<(), Infallible> {
    let bit = match slot {
      Slot::First => FIRST_SIGNAL,
      Slot::Second => SECOND_SIGNAL,
    };
    let _previous = self.signals.fetch_or(bit, Ordering::SeqCst);

    Ok(())
  }

  pub fn has_signal(&self) -> Result<Option<()>, Infallible> {
    Ok(match self.signals.load(Ordering::SeqCst) {
      0 => None,
      1..=u8::MAX => Some(()),
    })
  }

  pub fn take(&self) -> Result<Completions, Infallible> {
    let signals = self.signals.swap(0, Ordering::SeqCst);
    Ok(match (signals & FIRST_SIGNAL, signals & SECOND_SIGNAL) {
      (0, 0) => Completions::Waiting,
      (0, 1..=u8::MAX) => Completions::Second,
      (1..=u8::MAX, 0) => Completions::First,
      (1..=u8::MAX, 1..=u8::MAX) => Completions::Both,
    })
  }
}

#[cfg(all(test, feature = "host"))]
mod tests {
  use super::{Completions, Pending, Slot};

  #[test]
  fn signals_from_two_producers_survive_until_taken() {
    let pending = Pending::default();
    std::thread::scope(|scope| {
      let _first = scope.spawn(|| {
        let Ok(()) = pending.signal(Slot::First);
        let Ok(()) = pending.signal(Slot::First);
      });
      let _second = scope.spawn(|| {
        let Ok(()) = pending.signal(Slot::Second);
      });
    });

    assert_eq!(pending.has_signal(), Ok(Some(())));
    assert_eq!(pending.take(), Ok(Completions::Both));
    assert_eq!(pending.take(), Ok(Completions::Waiting));
  }
}
