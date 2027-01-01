//! The Astronomical Almanac's low-precision solar position.

use console_core_never::Never;

use crate::Coordinates;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct UnixSeconds(pub f64);

impl From<f64> for UnixSeconds {
  fn from(seconds: f64) -> Self {
    Self(seconds)
  }
}

/// Transcendental functions supplied by the target math library.
pub trait Trigonometry {
  fn sin(angle: f64) -> f64;
  fn cos(angle: f64) -> f64;
  fn asin(value: f64) -> f64;
  fn atan2(y: f64, x: f64) -> f64;
  fn remainder(value: f64, period: f64) -> f64;
}

const EPOCH: f64 = 946_728_000.0;

fn days(unix: UnixSeconds) -> Result<f64, Never> {
  Ok((unix.0 - EPOCH) / 86_400.0)
}

pub fn height<M: Trigonometry>(at: &Coordinates, unix: UnixSeconds) -> Result<f64, Never> {
  let days_since_2000 = days(unix)?;

  let turns = |degrees: f64| M::remainder(degrees, 360.0).to_radians();

  let mean_longitude = turns(280.460 + 0.985_647_4 * days_since_2000);
  let anomaly = turns(357.528 + 0.985_600_3 * days_since_2000);
  let ecliptic = mean_longitude
    + (1.915_f64).to_radians() * M::sin(anomaly)
    + (0.020_f64).to_radians() * M::sin(2.0 * anomaly);
  let tilt = (23.439 - 0.000_000_4 * days_since_2000).to_radians();

  let right_ascension = M::atan2(M::cos(tilt) * M::sin(ecliptic), M::cos(ecliptic));
  let declination = M::asin(M::sin(tilt) * M::sin(ecliptic));

  let sidereal = M::remainder(
    18.697_374_558 + 24.065_709_824_419_08 * days_since_2000,
    24.0,
  );
  let local = sidereal * 15.0 + at.longitude.0;
  let hour_angle = (local - right_ascension.to_degrees()).to_radians();

  let latitude = at.latitude.0.to_radians();

  let elevation = M::sin(latitude) * M::sin(declination)
    + M::cos(latitude) * M::cos(declination) * M::cos(hour_angle);
  Ok(M::asin(elevation.clamp(-1.0, 1.0)).to_degrees())
}

pub fn along_the_year<M: Trigonometry>(unix: UnixSeconds) -> Result<f64, Never> {
  let days_since_2000 = days(unix)?;

  let turns = |degrees: f64| M::remainder(degrees, 360.0).to_radians();
  let anomaly = turns(357.528 + 0.985_600_3 * days_since_2000);
  let ecliptic = turns(280.460 + 0.985_647_4 * days_since_2000)
    + (1.915_f64).to_radians() * M::sin(anomaly)
    + (0.020_f64).to_radians() * M::sin(2.0 * anomaly);

  Ok(M::remainder(ecliptic.to_degrees(), 360.0))
}
