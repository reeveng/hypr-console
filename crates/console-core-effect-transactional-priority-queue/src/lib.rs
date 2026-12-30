//! Stage ordered work in a fixed-size transaction. The least value is first.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::{Never, portable::Effect};

#[derive(Clone, Copy)]
pub struct PriorityQueue<T, const N: usize>([Option<T>; N]);

impl<T: Ord + Copy, const N: usize> PriorityQueue<T, N> {
  pub const EMPTY: Self = Self([None; N]);

  #[must_use = "this effect does nothing until it is run"]
  pub fn offer(value: T) -> impl Effect<(), T, Self> {
    move |queue: &mut Self| {
      let slot = queue
        .0
        .iter_mut()
        .find(|slot| slot.is_none())
        .ok_or(value)?;
      *slot = Some(value);
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn take() -> impl Effect<Option<T>, Never, Self> {
    |queue: &mut Self| {
      let first = queue
        .0
        .iter_mut()
        .flat_map(|slot| slot.as_ref().copied().map(|value| (value, slot)))
        .min_by_key(|(value, _)| *value);
      Ok(first.and_then(|(_, slot)| slot.take()))
    }
  }
}
