//! A reusable slot whose generation identifies its current occupant.
//! A vacant slot keeps caller-supplied metadata and its last issued generation,
//! which is zero for a fresh slot.

#![no_std]
#![forbid(unsafe_code)]

use core::cmp::Ordering;
use core::convert::Infallible;

#[derive(Clone, Debug)]
pub struct OperationSlot<T, V = ()> {
  generation: u64,
  entry: SlotEntry<T, V>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotEntry<T, V> {
  Occupied(T),
  Vacant(V),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InsertError {
  Occupied,
  Exhausted,
}

impl<T, V> OperationSlot<T, Option<V>> {
  pub const EMPTY: Self = Self {
    generation: 0,
    entry: SlotEntry::Vacant(None),
  };
}

impl<T, V> OperationSlot<T, V> {
  pub const fn vacant(value: V, generation: u64) -> Result<Self, Infallible> {
    Ok(Self {
      generation,
      entry: SlotEntry::Vacant(value),
    })
  }

  pub fn entry(&self) -> Result<SlotEntry<&T, &V>, Infallible> {
    Ok(match &self.entry {
      SlotEntry::Occupied(occupant) => SlotEntry::Occupied(occupant),
      SlotEntry::Vacant(metadata) => SlotEntry::Vacant(metadata),
    })
  }

  pub fn occupied_mut(&mut self) -> Result<Option<&mut T>, Infallible> {
    Ok(match &mut self.entry {
      SlotEntry::Occupied(occupant) => Some(occupant),
      SlotEntry::Vacant(_) => None,
    })
  }

  pub fn insert_with(&mut self, make: impl FnOnce(u64) -> T) -> Result<u64, InsertError> {
    match self.entry {
      SlotEntry::Occupied(_) => Err(InsertError::Occupied),
      SlotEntry::Vacant(_) => {
        let generation = self
          .generation
          .checked_add(1)
          .ok_or(InsertError::Exhausted)?;
        self.entry = SlotEntry::Occupied(make(generation));
        self.generation = generation;

        Ok(generation)
      }
    }
  }

  pub fn get(&self, generation: u64) -> Result<Option<&T>, Infallible> {
    Ok(match (generation.cmp(&self.generation), &self.entry) {
      (Ordering::Equal, SlotEntry::Occupied(occupant)) => Some(occupant),
      (Ordering::Equal, SlotEntry::Vacant(_)) | (Ordering::Less | Ordering::Greater, _) => None,
    })
  }

  pub fn remove(&mut self, generation: u64, vacancy: V) -> Result<Option<T>, Infallible> {
    Ok(match (generation.cmp(&self.generation), &self.entry) {
      (Ordering::Equal, SlotEntry::Occupied(_)) => {
        match core::mem::replace(&mut self.entry, SlotEntry::Vacant(vacancy)) {
          SlotEntry::Occupied(removed) => Some(removed),
          SlotEntry::Vacant(_) => None,
        }
      }
      (Ordering::Equal, SlotEntry::Vacant(_)) | (Ordering::Less | Ordering::Greater, _) => None,
    })
  }
}

#[doc = "One replaceable request. Cancellation revokes the reply even when the worker cannot interrupt the effect. Generations belong to this owner."]
pub struct LatestOperation(OperationSlot<()>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplyStatus {
  Current,
  Stale,
}

impl Default for LatestOperation {
  fn default() -> Self {
    Self::EMPTY
  }
}

impl LatestOperation {
  pub const EMPTY: Self = Self(OperationSlot {
    generation: 0,
    entry: SlotEntry::Vacant(()),
  });

  pub fn begin(&mut self) -> Result<u64, InsertError> {
    let Ok(()) = self.cancel();
    self.0.insert_with(|_generation| ())
  }

  pub fn cancel(&mut self) -> Result<(), Infallible> {
    self.0.entry = SlotEntry::Vacant(());
    Ok(())
  }

  pub fn complete(&mut self, generation: u64) -> Result<ReplyStatus, Infallible> {
    let Ok(removed) = self.0.remove(generation, ());
    Ok(removed.map_or(ReplyStatus::Stale, |()| ReplyStatus::Current))
  }
}

#[cfg(test)]
mod tests {
  use super::{InsertError, LatestOperation, OperationSlot, ReplyStatus, SlotEntry};
  use console_core_arithmetic::WithinLimitsSubtract;

  #[test]
  fn cancellation_replacement_and_delivery_revoke_a_reply() -> Result<(), InsertError> {
    let mut pending = LatestOperation::default();
    let first = pending.begin()?;
    let second = pending.begin()?;
    assert_eq!(pending.complete(first), Ok(ReplyStatus::Stale));
    assert_eq!(pending.complete(second), Ok(ReplyStatus::Current));
    assert_eq!(pending.complete(second), Ok(ReplyStatus::Stale));
    let third = pending.begin()?;
    let Ok(()) = pending.cancel();
    assert_eq!(pending.complete(third), Ok(ReplyStatus::Stale));
    Ok(())
  }

  #[test]
  fn an_exhausted_replacement_also_revokes_the_previous_reply() {
    let Ok(slot) = OperationSlot::vacant((), u64::MAX.within_limits_subtract(1));
    let mut pending = LatestOperation(slot);
    assert_eq!(pending.begin(), Ok(u64::MAX));
    assert_eq!(pending.begin(), Err(InsertError::Exhausted));
    assert_eq!(pending.complete(u64::MAX), Ok(ReplyStatus::Stale));
  }

  #[test]
  fn an_exhausted_generation_cannot_revive_an_old_key() {
    let Ok(mut slot) = OperationSlot::vacant((), u64::MAX.within_limits_subtract(1));
    assert_eq!(slot.insert_with(|_| 42), Ok(u64::MAX));
    assert_eq!(slot.insert_with(|_| 0), Err(InsertError::Occupied));
    assert_eq!(
      slot.remove(u64::MAX.within_limits_subtract(1), ()),
      Ok(None)
    );
    assert_eq!(slot.remove(u64::MAX, ()), Ok(Some(42)));
    assert_eq!(slot.insert_with(|_| 0), Err(InsertError::Exhausted));
    assert_eq!(slot.entry(), Ok(SlotEntry::Vacant(&())));
  }
}
