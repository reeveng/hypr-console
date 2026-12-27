//! The charge ceiling presented by a battery and the values accepted by the UI.

use alloc::string::String;
use console_core_arithmetic::Percent;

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

  match payload.parse::<u8>() {
    Ok(value) => checked(value),
    Err(_invalid_integer) => Ok(None),
  }
}

pub fn checked(value: u8) -> Result<Option<u8>, Never> {
  let Ok(percent) = Percent::of(value);
  Ok(match percent {
    None | Some(Percent::ZERO) => None,
    Some(_) => Some(value),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn text_and_driver_limits_accept_the_same_nonzero_percentages() {
    for number in 0..=u8::MAX {
      let expected = (1..=100).contains(&number).then_some(number);
      assert_eq!(checked(number), Ok(expected));
      assert_eq!(percent(&alloc::format!(" {number} % ")), Ok(expected));
    }

    for invalid in ["", "-1", "256", "40.5", "80%%"] {
      assert_eq!(percent(invalid), Ok(None));
    }
  }
}
