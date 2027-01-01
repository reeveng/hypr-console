//! Library locations, supported formats, track selection and time units.

pub mod library;
pub mod selection;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Seconds(pub f64);

impl From<f64> for Seconds {
  fn from(seconds: f64) -> Self {
    Self(seconds)
  }
}
