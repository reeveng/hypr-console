//! One checked preference keeps the two temperatures and both ramps consistent.
//! The last two fields anchor the ramps in UTC only when the sun is unavailable.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, checked_in,
};
use console_core_color::temperature::{MAX_KELVIN, MIN_KELVIN};
use console_core_never::Never;
use console_core_schema::{Codec, Schema, Unsigned};
use console_core_words::Words;
use console_device_preferences::Preference;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Schedule {
  pub day: u32,
  pub night: u32,
  pub dusk: u32,
  pub dawn: u32,
  pub step: u32,
  pub sunset: u32,
  pub sunrise: u32,
}

pub struct ScheduleSchema;

pub const SCHEDULE: Preference<ScheduleSchema> = Preference {
  key: "night-light-schedule",
  schema: ScheduleSchema,
  fallback: Schedule {
    day: 6500,
    night: 3000,
    dusk: 120,
    dawn: 30,
    step: 3,
    sunset: 19 * 60 + 30,
    sunrise: 7 * 60,
  },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
#[schema(key)]
pub enum Field {
  #[words(key = "day", label = "Day temperature (K)")]
  Day,
  #[words(key = "night", label = "Night temperature (K)")]
  Night,
  #[words(key = "dusk", label = "Sunset transition (minutes)")]
  Dusk,
  #[words(key = "dawn", label = "Sunrise transition (minutes)")]
  Dawn,
  #[words(key = "step", label = "Fallback step (minutes)")]
  Step,
  #[words(key = "sunset", label = "Fallback sunset (UTC)")]
  Sunset,
  #[words(key = "sunrise", label = "Fallback sunrise (UTC)")]
  Sunrise,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Words)]
pub enum InvalidSchedule {
  #[words(message = "Enter 1000 to 20000 K")]
  Temperature,
  #[words(message = "Enter 1 to 360 minutes")]
  Transition,
  #[words(message = "Enter 1 to 30 minutes")]
  Step,
  #[words(message = "Enter a UTC time as HH:MM from 00:00 to 23:59")]
  Clock,
  #[words(message = "Missing schedule field")]
  Missing,
  #[words(message = "Too many schedule fields")]
  Extra,
  #[words(message = "Night temperature must be below day temperature")]
  TemperatureOrder,
  #[words(message = "The step must fit both transitions")]
  StepLength,
  #[words(
    message = "Start dawn at or after midnight. Sunrise must precede sunset and dusk must finish before midnight."
  )]
  TimeOrder,
}

impl std::fmt::Display for InvalidSchedule {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let Ok(message) = self.message();
    out.write_str(message)
  }
}

impl std::error::Error for InvalidSchedule {}

impl Field {
  fn entry(self, schedule: &mut Schedule) -> Result<&mut u32, Never> {
    Ok(match self {
      Self::Day => &mut schedule.day,
      Self::Night => &mut schedule.night,
      Self::Dusk => &mut schedule.dusk,
      Self::Dawn => &mut schedule.dawn,
      Self::Step => &mut schedule.step,
      Self::Sunset => &mut schedule.sunset,
      Self::Sunrise => &mut schedule.sunrise,
    })
  }

  fn bounds(self) -> Result<Unsigned, Never> {
    Ok(Unsigned(match self {
      Self::Day | Self::Night => MIN_KELVIN..=MAX_KELVIN,
      Self::Dusk | Self::Dawn => 1..=360,
      Self::Step => 1..=30,
      Self::Sunset | Self::Sunrise => 0..=1439,
    }))
  }

  pub fn formatted(self, mut schedule: Schedule) -> Result<String, Never> {
    let Ok(value) = self.entry(&mut schedule);

    match self {
      Self::Sunset | Self::Sunrise => clock(*value),
      Self::Day | Self::Night | Self::Dusk | Self::Dawn | Self::Step => Ok(value.to_string()),
    }
  }

  fn invalid(self) -> Result<InvalidSchedule, Never> {
    Ok(match self {
      Self::Day | Self::Night => InvalidSchedule::Temperature,
      Self::Dusk | Self::Dawn => InvalidSchedule::Transition,
      Self::Step => InvalidSchedule::Step,
      Self::Sunset | Self::Sunrise => InvalidSchedule::Clock,
    })
  }

  fn parse(self, input: &str) -> Result<u32, InvalidSchedule> {
    let Ok(bounds) = self.bounds();
    let Ok(fault) = self.invalid();

    match self {
      Self::Sunset | Self::Sunrise => minutes(input),
      Self::Day | Self::Night | Self::Dusk | Self::Dawn | Self::Step => {
        bounds.decode(input).map_err(|_| fault)
      }
    }
  }

  pub fn change(self, mut schedule: Schedule, input: &str) -> Result<Schedule, InvalidSchedule> {
    let Ok(value) = self.entry(&mut schedule);
    let parsed = self.parse(input.trim())?;
    *value = parsed;
    SCHEDULE.schema.check(&schedule)?;
    Ok(schedule)
  }
}

pub fn clock(minutes: u32) -> Result<String, Never> {
  Ok(format!(
    "{:02}:{:02}",
    minutes.within_limits_divide(60),
    minutes.wrapping_rem(60)
  ))
}

fn minutes(input: &str) -> Result<u32, InvalidSchedule> {
  const FORMAT: InvalidSchedule = InvalidSchedule::Clock;
  let (hour, minute) = input.split_once(':').ok_or(FORMAT)?;

  match (hour.as_bytes(), minute.as_bytes()) {
    ([b'0'..=b'2', b'0'..=b'9'], [b'0'..=b'5', b'0'..=b'9']) => {}
    _ => return Err(FORMAT),
  }

  let hours = Unsigned(0..=23).decode(hour).map_err(|_| FORMAT)?;
  let minutes = Unsigned(0..=59).decode(minute).map_err(|_| FORMAT)?;
  Ok(hours.within_limits_multiply(60).within_limits_add(minutes))
}

impl Schema for ScheduleSchema {
  type Value = Schedule;
  type Encoded = str;
  type Requirements = ();
  type Description = &'static [Field];
  type Error = InvalidSchedule;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Field::VARIANTS)
  }

  fn check(&self, value: &Schedule) -> Result<(), InvalidSchedule> {
    let mut copy = *value;

    for field in Field::VARIANTS {
      let Ok(number) = field.entry(&mut copy);
      let Ok(bounds) = field.bounds();
      let Ok(fault) = field.invalid();
      bounds.check(number).map_err(|_| fault)?;
    }

    value.check_order()
  }

  fn read(&self, encoded: &str, _: &mut ()) -> Result<Schedule, InvalidSchedule> {
    let mut values = encoded.split_ascii_whitespace();
    let mut result = SCHEDULE.fallback;

    for field in Field::VARIANTS {
      let text = values.next().ok_or(InvalidSchedule::Missing)?;
      let Ok(number) = field.entry(&mut result);
      let parsed = field.parse(text)?;
      *number = parsed;
    }

    values
      .next()
      .map_or(Ok(result), |_| Err(InvalidSchedule::Extra))
  }

  fn write(&self, value: &Schedule, _: &mut ()) -> Result<String, InvalidSchedule> {
    let fields = Field::VARIANTS.iter().map(|field| {
      let Ok(text) = field.formatted(*value);
      text
    });
    Ok(fields.collect::<Vec<_>>().join(" "))
  }
}

impl Schedule {
  fn check_order(&self) -> Result<(), InvalidSchedule> {
    checked_in(self.night, ..self.day).map_err(|_| InvalidSchedule::TemperatureOrder)?;
    checked_in(self.step, ..=self.dusk.min(self.dawn))
      .map_err(|_| InvalidSchedule::StepLength)?;
    checked_in(self.sunrise, self.dawn..self.sunset).map_err(|_| InvalidSchedule::TimeOrder)?;
    checked_in(self.sunset.within_limits_add(self.dusk), ..1440)
      .map_err(|_| InvalidSchedule::TimeOrder)?;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn schedule_is_one_checked_assignment() {
    let default = "6500 3000 120 30 3 19:30 07:00";
    assert_eq!(
      SCHEDULE.schema.encode(&SCHEDULE.fallback).as_deref(),
      Ok(default)
    );
    assert_eq!(SCHEDULE.schema.decode(default), Ok(SCHEDULE.fallback));
    let custom = "5500 2600 75 40 4 20:10 06:45";
    let Ok(profile) = console_device_preferences::Profile::from_text(&format!(
      "night-light-schedule={custom}\nnight-light-schedule={default}"
    ));
    let Ok(value) = SCHEDULE.resolve(&profile);
    assert_eq!(SCHEDULE.schema.encode(&value).as_deref(), Ok(custom));
    assert_eq!(
      console_core_schema::laws::round_trip(&SCHEDULE.schema, &value),
      Ok(())
    );
  }

  #[test]
  fn rejects_invalid_bounds_and_overlapping_transitions() {
    use InvalidSchedule::*;

    for (field, invalid, fault) in [
      (Field::Day, "20001", Temperature),
      (Field::Night, "999", Temperature),
      (Field::Night, "6500", TemperatureOrder),
      (Field::Day, "2999", TemperatureOrder),
      (Field::Dawn, "0", Transition),
      (Field::Dusk, "361", Transition),
      (Field::Step, "0", Step),
      (Field::Dawn, "2", StepLength),
      (Field::Sunrise, "00:20", TimeOrder),
      (Field::Sunset, "22:01", TimeOrder),
      (Field::Sunrise, "19:30", TimeOrder),
      (Field::Sunset, "24:00", Clock),
      (Field::Sunrise, "07:60", Clock),
      (Field::Sunset, "7:1", Clock),
      (Field::Step, "31", Step),
    ] {
      assert_eq!(
        field.change(SCHEDULE.fallback, invalid),
        Err(fault),
        "{field:?} {invalid}"
      );
    }

    assert_eq!(
      SCHEDULE.schema.encode(&Schedule {
        step: 0,
        ..SCHEDULE.fallback
      }),
      Err(InvalidSchedule::Step)
    );
    assert_eq!(
      SCHEDULE.read(Some("6500 3000 0 30 3 19:30 07:00")),
      Ok(SCHEDULE.fallback)
    );
    assert_eq!(
      SCHEDULE
        .schema
        .decode("6500 3000 120 30 3 19:30 07:00 extra"),
      Err(InvalidSchedule::Extra)
    );
  }
}
