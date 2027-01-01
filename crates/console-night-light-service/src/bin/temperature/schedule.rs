//! Calculate the scheduled white point from the sun or the fallback clock.
//!
//! Sunrise and sunset use the apparent horizon for the sun's upper edge.
//! https://aa.usno.navy.mil/faq/RST_defs
//! When dawn overlaps dusk, the lower fraction of warmth determines the color.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply};
use console_core_iteration::reject::*;
use std::cmp::Ordering;

use console_core_never::Never;
use console_core_number_conversion::{Float, fitted};
use console_device_geolocation::Coordinates;
use console_device_geolocation::sun::{self, UnixSeconds};
use console_device_geolocation::timezone;
use console_device_preferences::Store;
use console_operating_system_atomic_writes::filesystem::FileSystem;
use console_operating_system_atomic_writes::{Effect, Reader};

use super::{Along, Curve, Kelvin, Step, Temperature, daylight, interpolate};
use console_night_light_client::Schedule;

const HORIZON_DEGREES: f64 = -0.833;
const SECONDS_PER_MINUTE: f64 = 60.0;

#[must_use = "run this effect to read the location and calculate the temperature"]
pub fn temperature<Settings: Store, Files: FileSystem + Reader>(
  fallback: &Curve,
  unix_seconds: i64,
) -> impl Effect<Temperature, Never, (Settings, Files)> {
  move |services: &mut (Settings, Files)| {
    let Ok(location) = timezone::known_location().run(services);

    match location {
      Some(place) => {
        let Ok(seconds) = unix_seconds.float();

        at_location(&place, UnixSeconds(seconds), fallback.settings)
      }
      None => at_utc(&fallback.steps, unix_seconds),
    }
  }
}

pub fn at_utc(curve: &[Step], unix_seconds: i64) -> Result<Temperature, Never> {
  let Ok(minute) = fitted::<i64, u32>(unix_seconds.rem_euclid(86_400).within_limits_divide(60));
  let step = curve
    .iter()
    .reject(|step| step.at > minute)
    .max_by_key(|step| step.at)
    .or_else(|| curve.iter().max_by_key(|step| step.at));

  Ok(match step {
    Some(active) => active.temperature,
    None => Temperature::Neutral,
  })
}

pub fn at_location(
  place: &Coordinates,
  unix: UnixSeconds,
  settings: Schedule,
) -> Result<Temperature, Never> {
  let Ok(now) = sun::height(place, unix);

  match now.partial_cmp(&HORIZON_DEGREES) {
    Some(Ordering::Equal | Ordering::Greater) => return daylight(settings),
    Some(Ordering::Less) | None => {}
  }

  let dusk_minutes = settings.dusk;
  let Ok(since_sunset) = elapsed_to_sun(place, unix, Direction::Before, dusk_minutes);
  let Ok(until_sunrise) = elapsed_to_sun(place, unix, Direction::After, settings.dawn);

  let dusk = since_sunset.within_limits_multiply(settings.dawn);
  let dawn = until_sunrise.within_limits_multiply(dusk_minutes);
  let along = match dusk.cmp(&dawn) {
    Ordering::Less | Ordering::Equal => Along {
      part: since_sunset,
      whole: dusk_minutes,
    },
    Ordering::Greater => Along {
      part: until_sunrise,
      whole: settings.dawn,
    },
  };
  let Ok(kelvin) = interpolate(
    Kelvin {
      from: settings.day,
      to: settings.night,
    },
    along,
  );

  Ok(Temperature::Kelvin(kelvin))
}

#[derive(Clone, Copy)]
enum Direction {
  Before,
  After,
}

fn elapsed_to_sun(
  place: &Coordinates,
  unix: UnixSeconds,
  direction: Direction,
  minutes: u32,
) -> Result<u32, Never> {
  let step = match direction {
    Direction::Before => -SECONDS_PER_MINUTE,
    Direction::After => SECONDS_PER_MINUTE,
  };
  let daylight = (1..minutes).find(|minute| {
    let time = UnixSeconds(unix.0 + f64::from(*minute) * step);
    let Ok(height) = sun::height(place, time);

    height >= HORIZON_DEGREES
  });

  Ok(match daylight {
    Some(found) => found,
    None => minutes,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_geolocation::{Latitude, Longitude};

  use console_night_light_client::SCHEDULE;
  const DAYLIGHT: u32 = 6500;
  const WARM: u32 = 3000;
  const EQUINOX_NOON: f64 = 1_774_008_000.0;
  const BRUSSELS: Coordinates = Coordinates {
    latitude: Latitude(50.85),
    longitude: Longitude(4.35),
  };
  const OTHER_SIDE: Coordinates = Coordinates {
    latitude: Latitude(-50.85),
    longitude: Longitude(-175.65),
  };

  #[test]
  fn the_same_time_can_be_daylight_or_night_by_location() {
    assert_eq!(
      at_location(&BRUSSELS, UnixSeconds(EQUINOX_NOON), SCHEDULE.fallback),
      Ok(Temperature::Neutral)
    );
    assert_eq!(
      at_location(&OTHER_SIDE, UnixSeconds(EQUINOX_NOON), SCHEDULE.fallback),
      Ok(Temperature::Kelvin(WARM))
    );
  }

  #[test]
  fn the_curve_warms_after_sunset_and_cools_before_sunrise() {
    let kelvin = |hours_from_noon| match at_location(
      &BRUSSELS,
      UnixSeconds(EQUINOX_NOON + hours_from_noon * 3600.0),
      SCHEDULE.fallback,
    ) {
      Ok(Temperature::Kelvin(kelvin)) => kelvin,
      Ok(Temperature::Neutral) => DAYLIGHT,
    };

    assert_eq!(kelvin(5.0), DAYLIGHT);
    assert!((WARM..DAYLIGHT).contains(&kelvin(7.0)));
    assert!(kelvin(6.5) > kelvin(7.0));
    assert_eq!(kelvin(9.0), WARM);
    assert_eq!(kelvin(17.0), WARM);
    assert!(kelvin(17.5) < kelvin(17.67));
    assert_eq!(kelvin(18.0), DAYLIGHT);
  }

  #[test]
  fn customized_sun_ramps_follow_the_horizon_instead_of_fallback_times() {
    let settings = Schedule {
      day: 5900,
      night: 2873,
      dusk: 10,
      dawn: 90,
      ..SCHEDULE.fallback
    };
    let at = |hours: f64| {
      at_location(
        &BRUSSELS,
        UnixSeconds(EQUINOX_NOON + hours * 3600.0),
        settings,
      )
    };
    assert_eq!(at(0.0), Ok(Temperature::Kelvin(5900)));
    assert_eq!(at(7.0), Ok(Temperature::Kelvin(2873)));
    assert!(matches!(at(17.0), Ok(Temperature::Kelvin(2874..5900))));
  }

  #[test]
  fn fallback_wraps_across_midnight() {
    const MORNING: i64 = 25_200;
    const DUSK_START: i64 = 70_200;
    let Ok(curve) = crate::temperature::curve(SCHEDULE.fallback);

    assert_eq!(at_utc(&curve.steps, 0), Ok(Temperature::Kelvin(WARM)));
    assert_eq!(at_utc(&curve.steps, -60), Ok(Temperature::Kelvin(WARM)));
    assert_eq!(at_utc(&curve.steps, MORNING), Ok(Temperature::Neutral));
    assert_eq!(
      at_utc(&curve.steps, DUSK_START),
      Ok(Temperature::Kelvin(DAYLIGHT))
    );
  }
}
