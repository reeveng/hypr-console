//! Reserve and return credits in the same exclusive transaction as other state.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;
use core::num::NonZeroU32;

#[derive(Clone, Copy)]
pub struct Credits {
  capacity: u32,
  free: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
  Exhausted,
  ExcessReturn,
}

impl Credits {
  pub const fn new(capacity: u32) -> Result<Self, console_core_state_machine::Never> {
    Ok(Self {
      capacity,
      free: capacity,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn reserve(count: NonZeroU32) -> impl Effect<(), Refused, Self> {
    move |credits: &mut Self| {
      let left = credits
        .free
        .checked_sub(count.get())
        .ok_or(Refused::Exhausted)?;
      credits.free = left;
      Ok(())
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn release(count: NonZeroU32) -> impl Effect<(), Refused, Self> {
    move |credits: &mut Self| {
      let next = credits
        .free
        .checked_add(count.get())
        .ok_or(Refused::ExcessReturn)?;
      (next <= credits.capacity)
        .then_some(())
        .ok_or(Refused::ExcessReturn)?;
      credits.free = next;
      Ok(())
    }
  }
}
