//! What it is doing outside.
//!
//! Open-Meteo, because it wants no account and no key: a machine that is given
//! to someone has nothing to sign up for and nothing to leak, and a service
//! that asks for a key is a service that stops working the day someone's key
//! is rotated by a person who has forgotten this device exists.
//!
//! What comes back is a WMO code, which is the number a weather station in any
//! country writes down for what it can see. The codes are finer than a picture
//! needs, so they are grouped here: this table's whole job is to turn ninety-
//! nine numbers into the handful of things there is a wallpaper for.
//!
//! A person reading a forecast wants the finer words, so `named` keeps them:
//! the ones Apple's Weather writes, since that is the forecast most people have
//! already learned to read. A code with no word is `None` rather than a guess,
//! and the panel leaves the line out rather than calling a sky it cannot read
//! cloudy.
//!
//! The reading is separate from the fetching, so what the service said can be
//! tested without the service.

use std::cmp::Ordering;
use std::fmt;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_words::Words;
use console_device_geolocation::Coordinates;
use serde::de::{DeserializeOwned, IgnoredAny};

use crate::{Effect, Local};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
pub enum Weather {
  #[words(word = "clear")]
  Clear,
  #[words(word = "cloud")]
  Cloud,
  #[words(word = "fog")]
  Fog,
  #[words(word = "rain")]
  Rain,
  #[words(word = "snow")]
  Snow,
  #[words(word = "storm")]
  Storm,
}

impl Weather {
  pub const EVERY: [Weather; 6] = [
    Weather::Clear,
    Weather::Cloud,
    Weather::Fog,
    Weather::Rain,
    Weather::Snow,
    Weather::Storm,
  ];

  pub fn of(word: &str) -> Result<Option<Self>, Never> {
    Weather::from_word(&word.trim().to_lowercase())
  }

  pub fn of_code(code: u32) -> Result<Self, Never> {
    let Ok((weather, _)) = condition(code);
    Ok(weather)
  }
}

pub fn label(code: u32) -> Result<Option<&'static str>, Never> {
  let Ok((_, label)) = condition(code);
  Ok(label)
}

const CONDITIONS: &[(core::ops::RangeInclusive<u32>, Weather, Option<&str>)] = &[
  (0..=0, Weather::Clear, Some("Clear")),
  (1..=1, Weather::Cloud, Some("Mostly Clear")),
  (2..=2, Weather::Cloud, Some("Partly Cloudy")),
  (3..=3, Weather::Cloud, Some("Cloudy")),
  (45..=45, Weather::Fog, Some("Foggy")),
  (48..=48, Weather::Fog, Some("Foggy")),
  (51..=55, Weather::Rain, Some("Drizzle")),
  (56..=57, Weather::Rain, Some("Freezing Drizzle")),
  (58..=60, Weather::Rain, None),
  (61..=61, Weather::Rain, Some("Rain")),
  (62..=62, Weather::Rain, None),
  (63..=63, Weather::Rain, Some("Rain")),
  (64..=64, Weather::Rain, None),
  (65..=65, Weather::Rain, Some("Heavy Rain")),
  (66..=67, Weather::Rain, Some("Freezing Rain")),
  (71..=71, Weather::Snow, Some("Snow")),
  (72..=72, Weather::Snow, None),
  (73..=73, Weather::Snow, Some("Snow")),
  (74..=74, Weather::Snow, None),
  (75..=75, Weather::Snow, Some("Heavy Snow")),
  (76..=76, Weather::Snow, None),
  (77..=77, Weather::Snow, Some("Flurries")),
  (80..=81, Weather::Rain, Some("Showers")),
  (82..=82, Weather::Rain, Some("Heavy Showers")),
  (85..=86, Weather::Snow, Some("Snow Showers")),
  (95..=95, Weather::Storm, Some("Thunderstorms")),
  (96..=96, Weather::Storm, Some("Hail")),
  (97..=98, Weather::Storm, None),
  (99..=99, Weather::Storm, Some("Hail")),
];

fn condition(code: u32) -> Result<(Weather, Option<&'static str>), Never> {
  Ok(
    match CONDITIONS
      .iter()
      .find(|(range, _, _)| range.contains(&code))
    {
      Some((_, weather, label)) => (*weather, *label),
      None => (Weather::Cloud, None),
    },
  )
}

pub const SERVICE: &str = "https://api.open-meteo.com/v1/forecast";

const MAX_ANSWER_BYTES: u64 = 256 * 1024;

#[derive(Debug)]
pub(crate) enum ReplyError {
  TooLarge,
  Malformed(serde_json::Error),
}

impl fmt::Display for ReplyError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::TooLarge => write!(
        to,
        "the weather service reply exceeds {MAX_ANSWER_BYTES} bytes"
      ),
      Self::Malformed(fault) => {
        write!(to, "the weather service reply could not be read: {fault}")
      }
    }
  }
}

pub(crate) fn decode<T: DeserializeOwned>(answer: &str) -> Result<T, ReplyError> {
  let bytes = u64::try_from(answer.len()).map_err(|_length_too_large| ReplyError::TooLarge)?;

  match bytes.cmp(&MAX_ANSWER_BYTES) {
    Ordering::Less | Ordering::Equal => {
      serde_json::from_str(answer).map_err(ReplyError::Malformed)
    }
    Ordering::Greater => Err(ReplyError::TooLarge),
  }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply<Current, Hourly = IgnoredAny, Daily = IgnoredAny> {
  pub(crate) current: Current,
  pub(crate) hourly: Option<Hourly>,
  pub(crate) daily: Option<Daily>,
  pub(crate) utc_offset_seconds: Option<i64>,
  #[serde(rename = "latitude")]
  _latitude: Option<IgnoredAny>,
  #[serde(rename = "longitude")]
  _longitude: Option<IgnoredAny>,
  #[serde(rename = "elevation")]
  _elevation: Option<IgnoredAny>,
  #[serde(rename = "generationtime_ms")]
  _generation_time: Option<IgnoredAny>,
  #[serde(rename = "timezone")]
  _timezone: Option<IgnoredAny>,
  #[serde(rename = "timezone_abbreviation")]
  _timezone_abbreviation: Option<IgnoredAny>,
  #[serde(rename = "current_units")]
  _current_units: Option<IgnoredAny>,
  #[serde(rename = "hourly_units")]
  _hourly_units: Option<IgnoredAny>,
  #[serde(rename = "daily_units")]
  _daily_units: Option<IgnoredAny>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrentCode {
  weather_code: u64,
  #[serde(rename = "time")]
  _time: Option<IgnoredAny>,
  #[serde(rename = "interval")]
  _interval: Option<IgnoredAny>,
}

pub fn request_url(at: &Coordinates) -> Result<String, Never> {
  Ok(format!(
    "{SERVICE}?latitude={:.4}&longitude={:.4}&current=weather_code",
    at.latitude.0, at.longitude.0
  ))
}

pub fn read(answer: &str) -> Result<Option<Weather>, Never> {
  let parsed: Reply<CurrentCode> = match decode(answer) {
    Ok(parsed) => parsed,
    Err(fault) => {
      console_core_logging::warn!("console-weather: {fault}");

      return Ok(None);
    }
  };

  let Ok(code) = console_core_number_conversion::fitted(parsed.current.weather_code);
  let Ok(weather) = Weather::of_code(code);

  Ok(Some(weather))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notified {
  #[default]
  NotYet,
  Already,
}

#[must_use = "this effect does nothing until it is run"]
pub fn now<ServiceProvider: Service>(
  at: Coordinates,
  told: Notified,
) -> impl Effect<(Option<Weather>, Notified), Never, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let mut next = told;
    let Ok(weather) = current(&at, &mut next, service);

    Ok((weather, next))
  }
}

fn current<S: Service>(
  at: &Coordinates,
  told: &mut Notified,
  service: &mut S,
) -> Result<Option<Weather>, Never> {
  let asked = request_url(at)?;

  match answer(&asked).run(service) {
    Ok(said) => {
      let read = read(&said)?;

      current_told(told, read)
    }
    Err(fault) => complain(told, &fault.to_string()),
  }
}

fn current_told(told: &mut Notified, read: Option<Weather>) -> Result<Option<Weather>, Never> {
  match read {
    Some(weather) => {
      *told = Notified::NotYet;

      Ok(Some(weather))
    }
    None => complain(told, "open-meteo answered with something this cannot read"),
  }
}

#[derive(Debug)]
pub enum FetchError {
  NotAsked(std::io::Error),
  Failed(std::process::ExitStatus),
  NotUtf8(std::string::FromUtf8Error),
}

impl fmt::Display for FetchError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      FetchError::NotAsked(fault) => write!(to, "the weather could not be asked for: {fault}"),
      FetchError::Failed(status) => write!(to, "open-meteo would not answer: curl {status}"),
      FetchError::NotUtf8(fault) => write!(to, "open-meteo answered with invalid UTF-8: {fault}"),
    }
  }
}

pub fn request_arguments(address: &str) -> Result<[&str; 5], Never> {
  Ok(["--silent", "--fail", "--max-time", "8", address])
}

pub trait Service {
  fn answer(&mut self, address: &str) -> Result<String, FetchError>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn answer<ServiceProvider: Service>(
  address: &str,
) -> impl Effect<String, FetchError, ServiceProvider> {
  move |service: &mut ServiceProvider| service.answer(address)
}

impl Service for Local {
  fn answer(&mut self, address: &str) -> Result<String, FetchError> {
    let Ok(mut asking) = Program::Curl.command();
    let Ok(arguments) = request_arguments(address);
    let said = console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      asking.args(arguments),
    )
    .map_err(FetchError::NotAsked)?;

    match said.status.code() {
      Some(0) => String::from_utf8(said.stdout).map_err(FetchError::NotUtf8),
      Some(_) | None => Err(FetchError::Failed(said.status)),
    }
  }
}

fn complain(told: &mut Notified, said: &str) -> Result<Option<Weather>, Never> {
  match *told {
    Notified::NotYet => {
      *told = Notified::Already;

      console_core_logging::warn!("{said}");
    }
    Notified::Already => {}
  }

  Ok(None)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_geolocation::{Latitude, Longitude};

  #[test]
  fn a_clear_sky_and_an_overcast_one_are_told_apart() {
    assert_eq!(Weather::of_code(0), Ok(Weather::Clear));
    assert_eq!(Weather::of_code(3), Ok(Weather::Cloud));
  }

  #[test]
  fn what_falls_as_water_is_rain_however_cold_it_is() {
    assert_eq!(Weather::of_code(56), Ok(Weather::Rain));
    assert_eq!(Weather::of_code(66), Ok(Weather::Rain));
    assert_eq!(Weather::of_code(77), Ok(Weather::Snow));
    assert_eq!(Weather::of_code(85), Ok(Weather::Snow));
  }

  #[test]
  fn a_thunderstorm_is_its_own_weather() {
    assert_eq!(Weather::of_code(95), Ok(Weather::Storm));
    assert_eq!(Weather::of_code(99), Ok(Weather::Storm));
  }

  #[test]
  fn a_code_nothing_knows_about_is_cloud() {
    assert_eq!(Weather::of_code(4), Ok(Weather::Cloud));
    assert_eq!(Weather::of_code(1000), Ok(Weather::Cloud));
  }

  #[test]
  fn the_reading_is_taken_out_of_what_the_service_answered() {
    let said = r#"{"latitude":52.0,"current":{"time":"2026-08-29T10:00","weather_code":61}}"#;
    assert_eq!(read(said), Ok(Some(Weather::Rain)));
  }

  #[test]
  fn an_answer_that_is_not_one_is_no_reading_at_all() {
    assert_eq!(read(""), Ok(None));
    assert_eq!(read("<html>down for maintenance</html>"), Ok(None));
    assert_eq!(read(r#"{"error":true,"reason":"out of range"}"#), Ok(None));
    assert_eq!(read(r#"{"current":{"time":"now"}}"#), Ok(None));
  }

  #[test]
  fn the_question_names_the_place_it_is_asked_about() {
    let Ok(asked) = request_url(&Coordinates {
      latitude: Latitude(13.7563),
      longitude: Longitude(100.5018),
    });

    assert!(asked.contains("latitude=13.7563"), "{asked}");
    assert!(asked.contains("longitude=100.5018"), "{asked}");
  }

  #[test]
  fn a_weather_is_written_and_read_as_the_same_word() {
    for weather in Weather::EVERY {
      let Ok(word) = weather.word();

      assert_eq!(Weather::of(word), Ok(Some(weather)));
    }

    assert_eq!(Weather::of("plague of frogs"), Ok(None));
  }

  #[test]
  fn a_code_is_named_as_finely_as_it_was_written_down() {
    assert_eq!(label(2), Ok(Some("Partly Cloudy")));
    assert_eq!(label(65), Ok(Some("Heavy Rain")));
    assert_eq!(label(4), Ok(None));
    assert_eq!(Weather::of_code(62), Ok(Weather::Rain));
    assert_eq!(label(62), Ok(None));
    assert_eq!(Weather::of_code(98), Ok(Weather::Storm));
    assert_eq!(label(98), Ok(None));
  }
}
