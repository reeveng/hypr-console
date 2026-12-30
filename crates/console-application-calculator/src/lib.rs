//! A calculator, the size of the one on a phone.
//!
//! The desktop card accepts keyboard input alongside touch and controller
//! presses. All three send the same keys to [`sum`].

#![cfg_attr(not(any(feature = "desktop", test)), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod arithmetic;
#[cfg(feature = "desktop")]
pub mod card;
pub mod sum;

#[cfg(feature = "desktop")]
pub use card::{COMMAND, WHO, card, card_with_format, door};

#[cfg(feature = "desktop")]
pub mod local;

pub mod configuration {
  pub use console_application_calculator_configuration::*;
}
