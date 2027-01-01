//! Evaluate solar position using the host's floating-point functions.

use console_core_geography::{Coordinates, sun};
use console_core_never::Never;
pub use sun::UnixSeconds;

struct HostMath;

impl sun::Trigonometry for HostMath {
  fn sin(angle: f64) -> f64 {
    angle.sin()
  }
  fn cos(angle: f64) -> f64 {
    angle.cos()
  }
  fn asin(value: f64) -> f64 {
    value.asin()
  }
  fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
  }
  fn remainder(value: f64, period: f64) -> f64 {
    value.rem_euclid(period)
  }
}

pub fn height(at: &Coordinates, unix: UnixSeconds) -> Result<f64, Never> {
  sun::height::<HostMath>(at, unix)
}

pub fn along_the_year(unix: UnixSeconds) -> Result<f64, Never> {
  sun::along_the_year::<HostMath>(unix)
}
