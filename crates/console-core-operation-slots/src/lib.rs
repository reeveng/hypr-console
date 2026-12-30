//! A reusable slot whose generation identifies its current occupant.
//! A vacant slot keeps caller-supplied metadata and its last issued generation,
//! which is zero for a fresh slot.
//!
//! Use [`LatestOperation`] when new work can start immediately, or
//! [`SerialOperation`] when a superseded worker must finish first. Use
//! [`OperationSlot`] directly when a completed value belongs in the slot
//! until its next use. All three consume replies with [`OperationSlot::remove`].
//!
//! Generations are local to the slot. Route replies to their original owner
//! and keep that owner's slot across cancellation and retries.
//! Use [`LatestOperation::progress`] or [`OperationSlot::get_mut`] for
//! intermediate updates. The owner checks ordering within a generation.
//!
//! ```
//! use console_core_operation_slots::{InsertError, LatestOperation};
//!
//! # fn main() -> Result<(), InsertError> {
//! let mut search = LatestOperation::default();
//! let first = search.begin_with(|_| "zen")?;
//! let retry = search.begin_with(|_| "zen")?;
//! assert_eq!(search.take(first), Ok(None));
//! assert_eq!(search.take(retry), Ok(Some("zen")));
//! assert_eq!(search.take(retry), Ok(None));
//! # Ok(())
//! # }
//! ```

#![no_std]
#![forbid(unsafe_code)]

use core::cmp::Ordering;
use core::convert::Infallible;

#[derive(Clone, Debug, PartialEq, Eq)]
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

  pub fn entry_mut(&mut self) -> Result<SlotEntry<&mut T, &mut V>, Infallible> {
    Ok(match &mut self.entry {
      SlotEntry::Occupied(occupant) => SlotEntry::Occupied(occupant),
      SlotEntry::Vacant(metadata) => SlotEntry::Vacant(metadata),
    })
  }

  pub fn occupied_mut(&mut self) -> Result<Option<&mut T>, Infallible> {
    let Ok(entry) = self.entry_mut();

    Ok(match entry {
      SlotEntry::Occupied(occupant) => Some(occupant),
      SlotEntry::Vacant(_) => None,
    })
  }

  #[doc = "Revoke any pending reply without resetting the generation."]
  pub fn clear(&mut self, vacancy: V) -> Result<(), Infallible> {
    self.entry = SlotEntry::Vacant(vacancy);
    Ok(())
  }

  #[doc = "On exhaustion the old reply stays revoked and the supplied vacancy remains."]
  pub fn replace_with(
    &mut self,
    vacancy: V,
    make: impl FnOnce(u64) -> T,
  ) -> Result<u64, InsertError> {
    let Ok(()) = self.clear(vacancy);
    self.insert_with(make)
  }

  pub fn insert_with(&mut self, make: impl FnOnce(u64) -> T) -> Result<u64, InsertError> {
    self.insert_checked(|generation| Ok((make(generation), generation)))
  }

  #[doc = "Validate the next generation against an external ID format before committing the slot."]
  #[doc = "An error leaves the previous generation and vacancy metadata intact."]
  pub fn insert_checked<Receipt, E: From<InsertError>>(
    &mut self,
    make: impl FnOnce(u64) -> Result<(T, Receipt), E>,
  ) -> Result<Receipt, E> {
    match self.entry {
      SlotEntry::Occupied(_) => Err(E::from(InsertError::Occupied)),
      SlotEntry::Vacant(_) => {
        let generation = self
          .generation
          .checked_add(1)
          .ok_or(InsertError::Exhausted)?;
        let (occupant, receipt) = make(generation)?;
        self.entry = SlotEntry::Occupied(occupant);
        self.generation = generation;

        Ok(receipt)
      }
    }
  }

  pub fn get(&self, generation: u64) -> Result<Option<&T>, Infallible> {
    Ok(match (generation.cmp(&self.generation), &self.entry) {
      (Ordering::Equal, SlotEntry::Occupied(occupant)) => Some(occupant),
      (Ordering::Equal, SlotEntry::Vacant(_)) | (Ordering::Less | Ordering::Greater, _) => None,
    })
  }

  #[doc = "Borrow only the matching occupant for an intermediate update."]
  pub fn get_mut(&mut self, generation: u64) -> Result<Option<&mut T>, Infallible> {
    match generation.cmp(&self.generation) {
      Ordering::Equal => self.occupied_mut(),
      Ordering::Less | Ordering::Greater => Ok(None),
    }
  }

  #[doc = "Consume only the matching occupant. Unknown and duplicate generations"]
  #[doc = "leave both an outstanding operation and any saved result untouched."]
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatestOperation<T = ()>(OperationSlot<T>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplyStatus {
  Current,
  Stale,
}

impl<T> Default for LatestOperation<T> {
  fn default() -> Self {
    Self::EMPTY
  }
}

impl<T> LatestOperation<T> {
  pub const EMPTY: Self = Self(OperationSlot {
    generation: 0,
    entry: SlotEntry::Vacant(()),
  });

  #[doc = "Replacement revokes the previous reply even if the generation is exhausted."]
  pub fn begin_with(&mut self, make: impl FnOnce(u64) -> T) -> Result<u64, InsertError> {
    self.0.replace_with((), make)
  }

  pub fn pending(&self) -> Result<Option<&T>, Infallible> {
    self.0.get(self.0.generation)
  }

  #[doc = "Update an in-flight request without settling it. A late progress"]
  #[doc = "message cannot borrow a replacement or revive a completed request."]
  pub fn progress(&mut self, generation: u64) -> Result<Option<&mut T>, Infallible> {
    self.0.get_mut(generation)
  }

  pub fn cancel(&mut self) -> Result<(), Infallible> {
    self.0.clear(())
  }

  #[doc = "Only the first matching reply can take the request that produced it."]
  pub fn take(&mut self, generation: u64) -> Result<Option<T>, Infallible> {
    self.0.remove(generation, ())
  }
}

impl LatestOperation {
  pub fn begin(&mut self) -> Result<u64, InsertError> {
    self.begin_with(|_generation| ())
  }

  pub fn complete(&mut self, generation: u64) -> Result<ReplyStatus, Infallible> {
    let Ok(removed) = self.take(generation);
    Ok(removed.map_or(ReplyStatus::Stale, |()| ReplyStatus::Current))
  }
}

#[doc = "One worker that must finish before the next can start. Superseding a"]
#[doc = "request revokes publication immediately but keeps the worker occupied."]
#[derive(Debug, PartialEq, Eq)]
pub struct SerialOperation(OperationSlot<ReplyStatus>);

impl Default for SerialOperation {
  fn default() -> Self {
    let Ok(slot) = OperationSlot::vacant((), 0);
    Self(slot)
  }
}

impl SerialOperation {
  pub fn begin(&mut self) -> Result<u64, InsertError> {
    self.0.insert_with(|_generation| ReplyStatus::Current)
  }

  pub fn pending(&self) -> Result<Option<ReplyStatus>, Infallible> {
    let Ok(entry) = self.0.entry();
    Ok(match entry {
      SlotEntry::Occupied(status) => Some(*status),
      SlotEntry::Vacant(()) => None,
    })
  }

  pub fn supersede(&mut self) -> Result<(), Infallible> {
    let Ok(pending) = self.0.occupied_mut();

    match pending {
      Some(status) => *status = ReplyStatus::Stale,
      None => {}
    }

    Ok(())
  }

  #[doc = "Only a matching reply releases the worker. A stale release can wake"]
  #[doc = "waiting work. Unknown and duplicate replies return None and do neither."]
  pub fn complete(&mut self, generation: u64) -> Result<Option<ReplyStatus>, Infallible> {
    self.0.remove(generation, ())
  }
}

#[cfg(test)]
mod tests {
  use super::{
    InsertError, LatestOperation, OperationSlot, ReplyStatus, SerialOperation, SlotEntry,
  };

  fn penultimate_generation() -> Result<u64, InsertError> {
    u64::MAX.checked_sub(1).ok_or(InsertError::Exhausted)
  }

  #[test]
  fn progress_keeps_the_request_live_only_until_cancellation_or_settlement()
  -> Result<(), InsertError> {
    let mut latest = LatestOperation::default();
    let first = latest.begin_with(|_| "first")?;
    let Ok(()) = latest.cancel();
    assert_eq!(latest.progress(first), Ok(None));
    let second = latest.begin_with(|_| "second")?;
    assert_eq!(latest.progress(first), Ok(None));
    let Ok(active) = latest.progress(second);

    match active {
      Some(pending) => *pending = "partial",
      None => {}
    }

    assert_eq!(latest.pending(), Ok(Some(&"partial")));
    assert_eq!(latest.take(second), Ok(Some("partial")));
    assert_eq!(latest.progress(second), Ok(None));
    Ok(())
  }

  #[test]
  fn late_replies_cannot_change_a_delivered_value() -> Result<(), InsertError> {
    let mut slot = OperationSlot::EMPTY;
    let first = slot.replace_with(None, |_| "query")?;
    let second = slot.replace_with(None, |_| "query")?;
    assert_eq!(slot.get_mut(first), Ok(None));
    assert_eq!(slot.get_mut(u64::MAX), Ok(None));
    assert_eq!(slot.remove(first, Some("old")), Ok(None));
    assert_eq!(slot.remove(second, Some("answer")), Ok(Some("query")));
    assert_eq!(slot.get_mut(second), Ok(None));
    assert_eq!(slot.remove(second, Some("duplicate")), Ok(None));
    assert_eq!(slot.entry(), Ok(SlotEntry::Vacant(&Some("answer"))));
    let Ok(()) = slot.clear(None);
    let third = slot.replace_with(None, |_| "query")?;
    assert_ne!(third, second);
    assert_eq!(slot.remove(second, Some("late")), Ok(None));
    assert_eq!(slot.entry(), Ok(SlotEntry::Occupied(&"query")));
    Ok(())
  }

  #[test]
  fn exhausted_replacement_keeps_the_callers_fallback() -> Result<(), InsertError> {
    let previous = penultimate_generation()?;
    let Ok(mut slot) = OperationSlot::vacant("hidden", previous);
    let last = slot.replace_with("hidden", |_| "reading")?;
    let replacement = slot.replace_with("unavailable", |_| "reading");
    assert_eq!(replacement, Err(InsertError::Exhausted));
    assert_eq!(slot.get_mut(last), Ok(None));
    assert_eq!(slot.remove(last, "late"), Ok(None));
    assert_eq!(slot.entry(), Ok(SlotEntry::Vacant(&"unavailable")));
    Ok(())
  }

  #[test]
  fn revocation_holds_the_worker_until_its_own_reply_arrives() -> Result<(), InsertError> {
    let mut worker = SerialOperation::default();
    let Ok(()) = worker.supersede();
    assert_eq!(worker.pending(), Ok(None));
    let first = worker.begin()?;
    assert_eq!(worker.pending(), Ok(Some(ReplyStatus::Current)));
    assert_eq!(worker.begin(), Err(InsertError::Occupied));
    let Ok(()) = worker.supersede();
    let Ok(()) = worker.supersede();
    assert_eq!(worker.pending(), Ok(Some(ReplyStatus::Stale)));
    assert_eq!(worker.begin(), Err(InsertError::Occupied));
    assert_eq!(worker.complete(0), Ok(None));
    assert_eq!(worker.complete(first), Ok(Some(ReplyStatus::Stale)));
    assert_eq!(worker.complete(first), Ok(None));
    let second = worker.begin()?;
    assert_ne!(first, second);
    assert_eq!(worker.complete(first), Ok(None));
    assert_eq!(worker.complete(second), Ok(Some(ReplyStatus::Current)));
    assert_eq!(worker.complete(second), Ok(None));
    assert_eq!(worker.pending(), Ok(None));
    Ok(())
  }

  #[test]
  fn a_serial_worker_never_wraps_its_last_generation() -> Result<(), InsertError> {
    let previous = penultimate_generation()?;
    let Ok(slot) = OperationSlot::vacant((), previous);
    let mut worker = SerialOperation(slot);
    assert_eq!(worker.begin(), Ok(u64::MAX));
    let Ok(()) = worker.supersede();
    assert_eq!(worker.complete(u64::MAX), Ok(Some(ReplyStatus::Stale)));
    assert_eq!(worker.begin(), Err(InsertError::Exhausted));
    assert_eq!(worker.pending(), Ok(None));
    assert_eq!(worker.complete(u64::MAX), Ok(None));
    Ok(())
  }

  #[test]
  fn identical_inputs_belong_to_distinct_attempts() -> Result<(), InsertError> {
    let mut pending = LatestOperation::default();
    let first = pending.begin_with(|id| (id, "song"))?;
    let second = pending.begin_with(|id| (id, "song"))?;
    assert_eq!(pending.take(first), Ok(None));
    assert_eq!(pending.pending(), Ok(Some(&(second, "song"))));
    assert_eq!(pending.take(second), Ok(Some((second, "song"))));
    assert_eq!(pending.take(second), Ok(None));
    let third = pending.begin_with(|id| (id, "song"))?;
    let Ok(()) = pending.cancel();
    let fourth = pending.begin_with(|id| (id, "song"))?;
    assert_eq!(pending.take(third), Ok(None));
    assert_eq!(pending.take(fourth), Ok(Some((fourth, "song"))));
    Ok(())
  }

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
  fn an_exhausted_replacement_also_revokes_the_previous_reply() -> Result<(), InsertError> {
    let previous = penultimate_generation()?;
    let Ok(slot) = OperationSlot::vacant((), previous);
    let mut pending = LatestOperation(slot);
    assert_eq!(pending.begin(), Ok(u64::MAX));
    assert_eq!(pending.begin(), Err(InsertError::Exhausted));
    assert_eq!(pending.complete(u64::MAX), Ok(ReplyStatus::Stale));
    Ok(())
  }

  #[test]
  fn an_unrepresentable_key_preserves_the_generation_and_vacancy() {
    let Ok(mut slot) = OperationSlot::vacant(7, 40);
    let refused: Result<(), InsertError> = slot.insert_checked(|_| Err(InsertError::Exhausted));

    assert_eq!(refused, Err(InsertError::Exhausted));
    assert_eq!(slot.entry(), Ok(SlotEntry::Vacant(&7)));
    assert_eq!(slot.insert_with(|_| 12), Ok(41));
    assert_eq!(slot.get(41), Ok(Some(&12)));
  }

  #[test]
  fn an_exhausted_generation_cannot_revive_an_old_key() -> Result<(), InsertError> {
    let previous = penultimate_generation()?;
    let Ok(mut slot) = OperationSlot::vacant((), previous);
    assert_eq!(slot.insert_with(|_| 42), Ok(u64::MAX));
    assert_eq!(slot.insert_with(|_| 0), Err(InsertError::Occupied));
    assert_eq!(slot.remove(previous, ()), Ok(None));
    assert_eq!(slot.remove(u64::MAX, ()), Ok(Some(42)));
    assert_eq!(slot.insert_with(|_| 0), Err(InsertError::Exhausted));
    assert_eq!(slot.entry(), Ok(SlotEntry::Vacant(&())));
    Ok(())
  }
}
