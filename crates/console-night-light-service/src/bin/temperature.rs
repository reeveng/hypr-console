//! The fallback display temperature curve and the location-aware schedule.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::whole_u32;

pub mod schedule;

use console_night_light_client::{SCHEDULE, Schedule, clock};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Temperature {
  Kelvin(u32),
  Neutral,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
  pub at: u32,
  pub temperature: Temperature,
}

pub struct Curve {
  pub settings: Schedule,
  pub steps: Vec<Step>,
}

pub fn daylight(settings: Schedule) -> Result<Temperature, Never> {
  use std::cmp::Ordering;
  Ok(match settings.day.cmp(&SCHEDULE.fallback.day) {
    Ordering::Equal => Temperature::Neutral,
    Ordering::Less | Ordering::Greater => Temperature::Kelvin(settings.day),
  })
}

pub fn curve(settings: Schedule) -> Result<Curve, Never> {
  let mut steps = Vec::new();
  let Schedule {
    day,
    night,
    dusk,
    dawn,
    step,
    sunset,
    sunrise,
  } = settings;
  let falling = dusk.div_ceil(step);
  let climbing = dawn.div_ceil(step);

  for part in 0..=falling {
    let elapsed = part.within_limits_multiply(step).min(dusk);
    let Ok(warmth) = interpolate(
      Kelvin {
        from: day,
        to: night,
      },
      Along {
        part: elapsed,
        whole: dusk,
      },
    );
    steps.push(Step {
      at: sunset.within_limits_add(elapsed),
      temperature: Temperature::Kelvin(warmth),
    });
  }

  for part in 1..climbing {
    let elapsed = part.within_limits_multiply(step);
    let Ok(warmth) = interpolate(
      Kelvin {
        from: night,
        to: day,
      },
      Along {
        part: elapsed,
        whole: dawn,
      },
    );
    steps.push(Step {
      at: sunrise
        .within_limits_subtract(dawn)
        .within_limits_add(elapsed),
      temperature: Temperature::Kelvin(warmth),
    });
  }

  let Ok(temperature) = daylight(settings);
  steps.push(Step {
    at: sunrise,
    temperature,
  });
  Ok(Curve { settings, steps })
}

pub fn configuration(settings: Schedule) -> Result<String, Never> {
  let mut said = String::from(HEAD);
  let Ok(curve) = curve(settings);

  for step in curve.steps {
    let Ok(clock) = clock(step.at);
    let setting = match step.temperature {
      Temperature::Kelvin(kelvin) => format!("temperature = {kelvin}"),
      Temperature::Neutral => "identity = true".to_string(),
    };
    said.push_str(&format!(
      "\nprofile {{\n    time = {clock}\n    {setting}\n}}\n"
    ));
  }

  Ok(said)
}

const HEAD: &str = "\
# The fallback Night Light schedule in UTC when Console has no location.
# `console-warm` applies the same temperatures around the local sunset and
# sunrise when a location is available.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Along {
  part: u32,
  whole: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kelvin {
  from: u32,
  to: u32,
}

fn interpolate(kelvin: Kelvin, along: Along) -> Result<u32, Never> {
  use console_core_arithmetic::{OutsideRange, checked_in};

  let part = match checked_in(along.part, ..along.whole) {
    Ok(0) => return Ok(kelvin.from),
    Ok(part) => part,
    Err(OutsideRange(_)) => return Ok(kelvin.to),
  };

  let fraction = f64::from(part) / f64::from(along.whole);
  let Ok(from) = mired(kelvin.from);
  let Ok(to) = mired(kelvin.to);
  let mireds = from + (to - from) * fraction;
  let Ok(tens) = whole_u32((1_000_000.0 / mireds) / 10.0);

  Ok(
    tens
      .within_limits_multiply(10)
      .clamp(kelvin.from.min(kelvin.to), kelvin.from.max(kelvin.to)),
  )
}

fn mired(kelvin: u32) -> Result<f64, Never> {
  Ok(1_000_000.0 / f64::from(kelvin))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_iteration::reject::*;

  pub const DAYLIGHT: u32 = 6500;

  pub const WARM: u32 = 3000;

  pub const DUSK: (u32, u32) = (19 * 60 + 30, 21 * 60 + 30);

  pub const DAY: u32 = 7 * 60;

  pub const DAWN: u32 = 30;

  fn default_steps() -> Result<Vec<Step>, Never> {
    let Ok(curve) = curve(SCHEDULE.fallback);
    Ok(curve.steps)
  }

  const A_CURVE: &str = "a curve";

  fn pairs(steps: &[Step]) -> Result<Vec<(&Step, &Step)>, Never> {
    Ok(steps.iter().zip(steps.iter().skip(1)).collect())
  }

  fn warmths(steps: &[Step], (from, to): (u32, u32)) -> Result<Vec<u32>, Never> {
    Ok(
      steps
        .iter()
        .reject(|step| !(from..=to).contains(&step.at))
        .flat_map(|step| match step.temperature {
          Temperature::Kelvin(kelvin) => Some(kelvin),
          Temperature::Neutral => None,
        })
        .collect(),
    )
  }

  #[test]
  fn the_curve_leaves_daylight_at_dusk_and_comes_back_at_seven() -> Result<(), &'static str> {
    let Ok(steps) = default_steps();
    let first = steps.first().ok_or(A_CURVE)?;
    let bottom = steps
      .iter()
      .find(|step| step.at == DUSK.1)
      .ok_or("the end of dusk")?;
    let last = steps.last().ok_or(A_CURVE)?;
    let morning = DAY.within_limits_subtract(DAWN);

    assert_eq!(first.at, DUSK.0);
    assert_eq!(first.temperature, Temperature::Kelvin(DAYLIGHT));
    assert_eq!(bottom.temperature, Temperature::Kelvin(WARM));
    assert!(
      !steps
        .iter()
        .any(|step| (DUSK.1.within_limits_add(1)..morning).contains(&step.at)),
      "the night is what happens when nothing is said, so nothing is said for it"
    );
    assert_eq!(last.at, DAY);
    assert_eq!(last.temperature, Temperature::Neutral);

    Ok(())
  }

  #[test]
  fn dusk_falls_and_dawn_climbs() {
    let Ok(steps) = default_steps();
    let Ok(pairs) = pairs(&steps);
    let midnights: Vec<&(&Step, &Step)> = pairs
      .iter()
      .reject(|(before, after)| before.at < after.at)
      .collect();

    assert_eq!(
      midnights.len(),
      1,
      "the curve crosses midnight at {midnights:?}"
    );

    let Ok(dusk) = warmths(&steps, DUSK);

    assert!(
      dusk
        .iter()
        .zip(dusk.iter().skip(1))
        .all(|(before, after)| before > after),
      "dusk does not fall: {dusk:?}"
    );

    let Ok(dawn) = warmths(&steps, (DAY.within_limits_subtract(DAWN), DAY));

    assert!(
      dawn
        .iter()
        .zip(dawn.iter().skip(1))
        .all(|(before, after)| before < after),
      "dawn does not climb: {dawn:?}"
    );
    assert!(
      dawn.first().is_some_and(|first| *first > WARM),
      "the climb starts above the night it is leaving"
    );
    assert!(
      dawn.last().is_some_and(|last| *last < DAYLIGHT),
      "the climb stops one short, because daylight is written as identity"
    );
  }

  #[test]
  fn no_step_is_big_enough_to_notification() {
    let Ok(steps) = default_steps();
    let Ok(pairs) = pairs(&steps);
    let biggest = pairs
      .iter()
      .flat_map(
        |(before, after)| match (before.temperature, after.temperature) {
          (Temperature::Kelvin(before_2), Temperature::Kelvin(after_2)) => {
            let Ok(after_3) = mired(after_2);
            let Ok(before_3) = mired(before_2);

            Some((after_3 - before_3).abs())
          }
          (Temperature::Neutral, Temperature::Kelvin(_) | Temperature::Neutral)
          | (Temperature::Kelvin(_), Temperature::Neutral) => None,
        },
      )
      .fold(0.0_f64, f64::max);

    assert!(
      biggest < 20.0,
      "one step moves {biggest} mireds, which is a jump"
    );
  }

  #[test]
  fn the_fallback_curve_can_be_printed_as_profiles() {
    let Ok(said) = configuration(SCHEDULE.fallback);
    let Ok(steps) = default_steps();

    assert!(said.starts_with('#'), "the file says what wrote it");
    assert!(said.contains("profile {\n    time = 19:30\n    temperature = 6500\n}\n"));
    assert!(said.contains("profile {\n    time = 21:30\n    temperature = 3000\n}\n"));
    assert!(said.contains("profile {\n    time = 07:00\n    identity = true\n}\n"));
    assert_eq!(said.matches("profile {").count(), steps.len());
  }

  #[test]
  fn warm_is_a_lamp_rather_than_daylight_or_a_fire() {
    const { assert!(WARM < 4500, "warm is not far enough from daylight to see") };

    const { assert!(WARM > 2000, "that is orange rather than warm") };
  }
}
