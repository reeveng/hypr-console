//! All deliveries that preserve each producer's order, bounded explicitly.
//!
//! Two producers can finish in either order even when each producer is FIFO.
//! A single transcript chooses one of those orders; this enumerates every
//! merge of the supplied streams for the existing transcript runner. The
//! limit is a refusal, never a truncated list that could be mistaken for an
//! exhaustive pass. Equal requests from different producers remain distinct
//! schedules, because their position in a producer is part of the scenario.

use alloc::{vec, vec::Vec};
use core::fmt;

use console_core_never::Never;
use console_core_number_conversion::{checked_index, fixed_index};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorationError {
  Limit(u32),
  Overflow,
}

enum Permutation {
  Advanced,
  Exhausted,
}

pub fn interleavings<R: Clone>(
  streams: &[&[R]],
  maximum: u32,
) -> Result<Vec<Vec<R>>, ExplorationError> {
  match maximum {
    0 => return Err(ExplorationError::Limit(maximum)),
    _ => {}
  }

  let request_count = streams.iter().try_fold(0_u64, |count, stream| {
    let Ok(stream_length) = fixed_index(stream.len());

    count
      .checked_add(stream_length)
      .ok_or(ExplorationError::Overflow)
  })?;
  let _capacity = checked_index(request_count).map_err(|_| ExplorationError::Overflow)?;
  let mut order = Vec::new();

  for (producer, stream) in streams.iter().enumerate() {
    let Ok(producer_id) = fixed_index(producer);
    order.extend(core::iter::repeat_n(producer_id, stream.len()));
  }

  let mut buffers = (vec![0_u64; streams.len()], Vec::new());

  explore(
    &mut order,
    maximum,
    &mut buffers,
    |(positions, schedules), order_2| {
      positions.fill(0);
      let mut requests = Vec::with_capacity(order_2.len());

      for &producer_id in order_2 {
        let producer = checked_index(producer_id).map_err(|_| ExplorationError::Overflow)?;
        let position = positions
          .get_mut(producer)
          .ok_or(ExplorationError::Overflow)?;
        let offset = checked_index(*position).map_err(|_| ExplorationError::Overflow)?;
        let request = streams
          .get(producer)
          .and_then(|stream| stream.get(offset))
          .ok_or(ExplorationError::Overflow)?;
        requests.push(request.clone());
        *position = position.saturating_add(1);
      }

      schedules.push(requests);

      Ok(())
    },
  )?;

  let (_positions, schedules) = buffers;

  Ok(schedules)
}

fn explore<C>(
  order: &mut [u64],
  maximum: u32,
  context: &mut C,
  mut visit: impl FnMut(&mut C, &[u64]) -> Result<(), ExplorationError>,
) -> Result<(), ExplorationError> {
  for _ in 0..maximum {
    visit(context, order)?;
    let Ok(progress) = next_order(order);

    match progress {
      Permutation::Advanced => {}
      Permutation::Exhausted => return Ok(()),
    }
  }

  Err(ExplorationError::Limit(maximum))
}

fn next_order(order: &mut [u64]) -> Result<Permutation, Never> {
  let from_pivot = match order
    .array_windows::<2>()
    .rposition(|[left, right]| left < right)
  {
    Some(position) => match order.get_mut(position..) {
      Some(tail) => tail,
      None => return Ok(Permutation::Exhausted),
    },
    None => return Ok(Permutation::Exhausted),
  };

  let (value, tail) = match from_pivot.split_first_mut() {
    Some(parts) => parts,
    None => return Ok(Permutation::Exhausted),
  };
  let successor = match tail.iter_mut().rfind(|candidate| **candidate > *value) {
    Some(candidate) => candidate,
    None => return Ok(Permutation::Exhausted),
  };

  core::mem::swap(value, successor);
  tail.reverse();

  Ok(Permutation::Advanced)
}

impl fmt::Display for ExplorationError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ExplorationError::Limit(maximum) => write!(
        to,
        "exploring every delivery order exceeds the limit of {maximum} schedules"
      ),
      ExplorationError::Overflow => to.write_str("the delivery schedule's length overflowed"),
    }
  }
}

impl core::error::Error for ExplorationError {}

#[cfg(kani)]
#[path = "../proofs/interleavings.rs"]
mod proofs;
