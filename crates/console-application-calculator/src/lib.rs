//! A calculator, the size of the one on a phone.
//!
//! Omarchy answers a sum typed into its launcher, and on a machine with a
//! keyboard that is the quicker road. This one has no keyboard in front of it:
//! typing is the on-screen keyboard, one letter at a time, so a sum is quicker
//! on keys that are already on the screen. [`sum`] is what the keys mean and
//! `card` draws them; the launcher can ask `sum` the day it wants to answer
//! a sum typed into it.

#![cfg_attr(not(any(feature = "desktop", test)), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod arithmetic;
#[cfg(feature = "desktop")]
pub mod card;
pub mod sum;

#[cfg(feature = "desktop")]
pub use card::{COMMAND, WHO, card, card_with_format, door};

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub mod linux;

pub mod configuration {
  pub use console_application_calculator_configuration::*;
}
