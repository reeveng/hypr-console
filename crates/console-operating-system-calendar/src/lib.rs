//! The local calendar operations used by Console applications.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{string::String, vec::Vec};

pub use console_core_state_machine::portable::{Effect, run_shared};
pub use console_core_time::Date;

pub const WEEK: u32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
  pub year: i32,
  pub number: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
  pub said: String,
  pub weekdays: Vec<String>,
  pub weeks: Vec<Vec<String>>,
}

pub trait Calendar {
  type Error: core::fmt::Display;

  fn today(&self) -> Result<Date, Self::Error>;

  fn grid(&self, at: Month) -> Result<Grid, Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn today<'provider, Provider: Calendar + ?Sized>()
-> impl Effect<Date, Provider::Error, &'provider Provider> {
  |calendar: &mut &'provider Provider| calendar.today()
}

#[must_use = "this effect does nothing until it is run"]
pub fn grid<'provider, Provider: Calendar + ?Sized>(
  at: Month,
) -> impl Effect<Grid, Provider::Error, &'provider Provider> {
  move |calendar: &mut &'provider Provider| calendar.grid(at)
}

mod gregorian;
pub use gregorian::{OutOfRange, since_epoch};
