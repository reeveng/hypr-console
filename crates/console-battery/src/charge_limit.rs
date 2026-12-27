//! The charge ceiling presented by a battery and the values accepted by the UI.

use console_core_iteration::reject::*;
use alloc::string::String;

use console_core_never::Never;

pub const COMMAND: &str = "charge-limit";

#[derive(Debug, PartialEq, Eq)]
pub struct Limit {
  pub battery: String,
  pub percent: u8,
}

#[must_use]
pub fn percent(text: &str) -> Result<Option<u8>, Never> {
  let trimmed = text.trim();
  let payload = match trimmed.strip_suffix('%') {
    Some(value) => value.trim_end(),
    None => trimmed,
  };

  Ok(
    match payload.parse::<u8>() {
      ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
      ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None,
    }
    .reject(|value| !(1..=100).contains(value)),
  )
}
