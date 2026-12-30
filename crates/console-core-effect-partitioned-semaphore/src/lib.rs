//! Require one permit in a caller-selected partition and one from a shared limit.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_semaphore::{Busy, Permit, Semaphore};
use console_core_state_machine::portable::Effect;
use core::num::NonZeroU32;

pub struct Partitions<const N: usize> {
  pub shared: Semaphore,
  pub limits: [Semaphore; N],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
  Unknown,
  Partition,
  Shared,
}

#[doc = "Both permits travel together until the admitted operation completes."]
#[must_use]
pub struct Admission<'a> {
  _local: Permit<'a>,
  _shared: Permit<'a>,
}

impl<const N: usize> Partitions<N> {
  #[must_use = "admission is attempted when the effect runs"]
  pub fn acquire<'a>(key: u32) -> impl Effect<Admission<'a>, Refused, &'a Self> {
    move |owner: &mut &'a Self| {
      let position = console_core_number_conversion::checked_index(key).map_err(|_outside_address_space| Refused::Unknown)?;
      let mut local = owner.limits.get(position).ok_or(Refused::Unknown)?;
      let first = Semaphore::acquire(NonZeroU32::MIN)
        .run(&mut local)
        .map_err(|Busy| Refused::Partition)?;
      let second = Semaphore::acquire(NonZeroU32::MIN)
        .run(&mut &owner.shared)
        .map_err(|Busy| Refused::Shared)?;
      Ok(Admission {
        _local: first,
        _shared: second,
      })
    }
  }
}
