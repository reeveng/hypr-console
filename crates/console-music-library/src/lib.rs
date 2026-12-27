//! Library locations, supported formats, track selection and time units.

pub mod library;
pub mod selection;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the scalar representation of a playback position, duration, or signed offset in seconds"
  )
)]
pub struct Seconds(pub f64);

impl From<f64> for Seconds {
  fn from(seconds: f64) -> Self {
    Self(seconds)
  }
}
