//! The units used by the astronomical and rendering calculations.

pub use console_device_geolocation::sun::UnixSeconds;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Fraction(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seconds(pub f64);

impl<'de> serde::Deserialize<'de> for Fraction {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    finite(deserializer).map(Self)
  }
}

impl<'de> serde::Deserialize<'de> for Seconds {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    finite(deserializer).map(Self)
  }
}

fn finite<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
  let value = <f64 as serde::Deserialize>::deserialize(deserializer)?;

  use std::num::FpCategory;

  match value.classify() {
    FpCategory::Zero | FpCategory::Subnormal | FpCategory::Normal => Ok(value),
    FpCategory::Nan | FpCategory::Infinite => Err(serde::de::Error::custom(
      "a wallpaper quantity must be finite",
    )),
  }
}
