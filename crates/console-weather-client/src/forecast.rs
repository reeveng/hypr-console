//! The week ahead, asked for in one question.
//!
//! What the wallpaper asks is one number, the sky right now. A forecast is the
//! temperature now and what it feels like, the day's hours, and the days after
//! it, and open-meteo answers all of that at once and in columns: one list of
//! times, and beside it one list per thing asked, each the same length.
//!
//! Times come back as seconds since the epoch, and the service says how far the
//! place's own clock is from that. Shifting them here once means an hour and a
//! weekday are arithmetic on a whole number rather than a date parsed out of a
//! string, and nothing downstream reads this machine's clock to say what hour
//! the forecast was written at: the answer carries its own `now`.
//!
//! Anything the answer is missing makes the whole of it unreadable, apart from
//! a chance of rain, which the service leaves empty for hours it has no model
//! of. An hour with no temperature is left out rather than drawn as zero.
//!
//! The answer is kept, as open-meteo wrote it, under the cache, and a forecast
//! younger than `FRESH_FOR` is not asked for again. The service models the
//! weather hourly and a panel is opened many times an hour, so asking at every
//! opening was eight seconds of network for an answer that could not have
//! changed. How old it is comes from the answer itself, the moment the service
//! said it was describing, so a clock that was wrong when it was kept cannot
//! make it look new.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::de::IgnoredAny;
use serde_json::Number;

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::Stored;
use console_core_never::Never;
use console_core_number_conversion::{fitted, whole_i32, whole_u8, whole_u32};
use console_device_locations::{Base, Locations};
use console_device_geolocation::Coordinates;

use crate::conditions::{self, FetchError, SERVICE, Service};
use crate::{Effect, Local};

const ASKED: &str = "&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code\
&hourly=temperature_2m,precipitation_probability,weather_code\
&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
&timezone=auto&timeformat=unixtime&forecast_days=7";

const HOUR: i64 = 3_600;

const DAY: i64 = 86_400;

const MINUTE: i64 = 60;

pub const FRESH_FOR: Seconds = Seconds(30 * 60);

const KEPT: &str = "console/forecast.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Seconds(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Unix(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
  Fresh,
  Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Degrees(pub i32);

pub use console_core_arithmetic::Percent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KilometersPerHour(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum Weekday {
  #[words(name = "Sunday")]
  Sunday,
  #[words(name = "Monday")]
  Monday,
  #[words(name = "Tuesday")]
  Tuesday,
  #[words(name = "Wednesday")]
  Wednesday,
  #[words(name = "Thursday")]
  Thursday,
  #[words(name = "Friday")]
  Friday,
  #[words(name = "Saturday")]
  Saturday,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Now {
  pub at: LocalTime,
  pub temperature: Degrees,
  pub feels_like: Degrees,
  pub humidity: Percent,
  pub wind: KilometersPerHour,
  pub code: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hour {
  pub at: LocalTime,
  pub temperature: Degrees,
  pub rain: Option<Percent>,
  pub code: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
  pub at: LocalTime,
  pub code: u32,
  pub low: Degrees,
  pub high: Degrees,
  pub rain: Option<Percent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forecast {
  pub asked: Unix,
  pub now: Now,
  pub hours: Vec<Hour>,
  pub days: Vec<Day>,
}

#[derive(Debug)]
pub enum Unforecast {
  Fetch(FetchError),
  Parse,
}

impl std::fmt::Display for Unforecast {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unforecast::Fetch(fault) => write!(to, "{fault}"),
      Unforecast::Parse => write!(to, "open-meteo answered with a forecast this cannot read"),
    }
  }
}

impl From<FetchError> for Unforecast {
  fn from(fault: FetchError) -> Self {
    Unforecast::Fetch(fault)
  }
}

impl LocalTime {
  pub fn hour(self) -> Result<u8, Never> {
    fitted(self.0.rem_euclid(DAY).div_euclid(HOUR))
  }

  pub fn on_the_hour(self) -> Result<LocalTime, Never> {
    Ok(LocalTime(
      self.0.within_limits_subtract(self.0.rem_euclid(HOUR)),
    ))
  }

  pub fn minute(self) -> Result<u8, Never> {
    fitted(self.0.rem_euclid(HOUR).div_euclid(MINUTE))
  }

  pub fn day(self) -> Result<i64, Never> {
    Ok(self.0.div_euclid(DAY))
  }

  pub fn weekday(self) -> Result<Weekday, Never> {
    let Ok(day) = self.day();

    let Ok(offset) = fitted::<_, u32>(day.within_limits_add(4).rem_euclid(7));
    let Ok(index) = console_core_number_conversion::index(offset);

    Ok(match Weekday::VARIANTS.get(index) {
      Some(weekday) => *weekday,
      None => Weekday::Saturday,
    })
  }
}

impl Forecast {
  pub fn freshness(&self, now: Unix) -> Result<Freshness, Never> {
    let age = Seconds(now.0.within_limits_subtract(self.asked.0));

    Ok(match age.cmp(&FRESH_FOR) {
      Ordering::Less => Freshness::Fresh,
      Ordering::Equal | Ordering::Greater => Freshness::Stale,
    })
  }
}

fn kept_at(cache: &Path) -> Result<PathBuf, Never> {
  Ok(cache.join(KEPT))
}

#[must_use = "run this effect to resolve the forecast cache path"]
pub fn cache_path<Places: Locations>() -> impl Effect<Option<PathBuf>, Never, Places> {
  |places: &mut Places| {
    let Ok(cache) = Base::Cache.user().run(places);

    cache.as_deref().map(kept_at).transpose()
  }
}

pub trait Cache {
  fn load(&mut self, at: &Path) -> Result<Stored, Never>;

  fn store(&mut self, at: &Path, reply: &str) -> Result<(), Never>;

  fn forget(&mut self, at: &Path) -> std::io::Result<()>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_cache<ForecastCache: Cache>(
  at: &Path,
) -> impl Effect<Option<Forecast>, Never, ForecastCache> {
  move |cache: &mut ForecastCache| {
    let Ok(held) = cache.load(at);

    match held {
      Stored::Text(said) => read(&said),
      Stored::Absent => Ok(None),
      Stored::Failed(fault) => {
        console_core_logging::warn!("console-weather: {}: {fault}", at.display());

        Ok(None)
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn cached<Places: Locations, ForecastCache: Cache>()
-> impl Effect<Option<Forecast>, Never, (Places, ForecastCache)> {
  |(places, cache): &mut (Places, ForecastCache)| {
    let Ok(path) = cache_path().run(places);

    cached_at(path.as_deref(), cache)
  }
}

fn cached_at(at: Option<&Path>, cache: &mut impl Cache) -> Result<Option<Forecast>, Never> {
  match at {
    Some(path) => read_cache(path).run(cache),
    None => Ok(None),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn refresh<Places: Locations, ForecastService: Service + Cache, Location>(
  now: Unix,
  locate: impl Effect<Coordinates, Never, Location>,
) -> impl Effect<Forecast, Unforecast, (Places, ForecastService, Location)> {
  move |(places, service, location): &mut (Places, ForecastService, Location)| {
    let Ok(path) = cache_path().run(places);
    let keep = path.as_deref();
    let Ok(fresh) = fresh_forecast(keep, service, now);

    match fresh {
      Some(kept) => return Ok(kept),
      None => {}
    }

    let Ok(coordinates) = locate.run(location);

    match fetch(&coordinates, keep).run(service) {
      Ok(forecast) => Ok(forecast),
      Err(fault) => {
        let Ok(fallback) = cached_at(keep, service);

        fallback.ok_or(fault)
      }
    }
  }
}

fn fresh_forecast(
  at: Option<&Path>,
  service: &mut impl Cache,
  now: Unix,
) -> Result<Option<Forecast>, Never> {
  let Ok(cached) = cached_at(at, service);
  Ok(cached.and_then(|kept| {
    let Ok(freshness) = kept.freshness(now);

    match freshness {
      Freshness::Fresh => Some(kept),
      Freshness::Stale => None,
    }
  }))
}

#[must_use = "run this effect to discard the cached forecast"]
pub fn forget_cache<Places: Locations, ForecastCache: Cache>()
-> impl Effect<(), Never, (Places, ForecastCache)> {
  |(places, cache): &mut (Places, ForecastCache)| {
    let Ok(at) = cache_path().run(places);

    let path = match at {
      Some(path) => path,
      None => return Ok(()),
    };

    remove_forecast(&path, cache)
  }
}

fn remove_forecast(path: &Path, cache: &mut impl Cache) -> Result<(), Never> {
  match cache.forget(path) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        console_core_logging::warn!("console-weather: {}: {fault}", path.display());
      }
    },
  }

  Ok(())
}

pub fn request_url(at: &Coordinates) -> Result<String, Never> {
  Ok(format!(
    "{SERVICE}?latitude={:.4}&longitude={:.4}{ASKED}",
    at.latitude.0, at.longitude.0
  ))
}

#[must_use = "this effect does nothing until it is run"]
pub fn fetch<ServiceProvider: Service + Cache>(
  at: &Coordinates,
  keep: Option<&Path>,
) -> impl Effect<Forecast, Unforecast, ServiceProvider> {
  move |service: &mut ServiceProvider| {
    let Ok(asked) = request_url(at);
    let said = conditions::answer(&asked).run(service)?;
    let Ok(parsed) = read(&said);
    let forecast = parsed.ok_or(Unforecast::Parse)?;

    match keep {
      Some(path) => {
        let Ok(()) = service.store(path, &said);
      }
      None => {}
    }

    Ok(forecast)
  }
}

fn write_forecast(at: &Path, reply: &str) -> std::io::Result<()> {
  match at.parent() {
    Some(folder) => {
      LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
        folder,
      ))?;
    }
    None => {}
  }

  LocalFiles::run(console_operating_system_atomic_writes::whole(at, reply.as_bytes()))
    .map_err(std::io::Error::other)
}

impl Cache for Local {
  fn load(&mut self, at: &Path) -> Result<Stored, Never> {
    LocalFiles::run(console_operating_system_atomic_writes::read(at))
  }

  fn store(&mut self, at: &Path, reply: &str) -> Result<(), Never> {
    match write_forecast(at, reply) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-weather: the forecast could not be kept: {fault}")
      }
    }

    Ok(())
  }

  fn forget(&mut self, at: &Path) -> std::io::Result<()> {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(at),
    )
  }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrentReply {
  time: i64,
  temperature_2m: Number,
  apparent_temperature: Number,
  relative_humidity_2m: Number,
  wind_speed_10m: Number,
  weather_code: u64,
  #[serde(rename = "interval")]
  _interval: Option<IgnoredAny>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HourlyReply {
  time: Box<[Option<i64>]>,
  temperature_2m: Box<[Option<Number>]>,
  precipitation_probability: Box<[Option<Number>]>,
  weather_code: Box<[Option<u64>]>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyReply {
  time: Box<[Option<i64>]>,
  weather_code: Box<[Option<u64>]>,
  temperature_2m_min: Box<[Option<Number>]>,
  temperature_2m_max: Box<[Option<Number>]>,
  precipitation_probability_max: Box<[Option<Number>]>,
}

pub fn read(answer: &str) -> Result<Option<Forecast>, Never> {
  let parsed: conditions::Reply<CurrentReply, HourlyReply, DailyReply> =
    match conditions::decode(answer) {
      Ok(parsed) => parsed,
      Err(_unreadable_reply) => return Ok(None),
    };
  let (offset, hourly, daily) = match (parsed.utc_offset_seconds, parsed.hourly, parsed.daily) {
    (Some(offset), Some(hourly), Some(daily)) => (offset, hourly, daily),
    (None, _, _) | (_, None, _) | (_, _, None) => return Ok(None),
  };
  let Ok(current) = now(&parsed.current, offset);
  Ok(current.map(|now| {
    let Ok(all_hours) = hours(&hourly, offset);
    let Ok(hours) = from_midnight(all_hours, now.at);
    let Ok(days) = days(&daily, offset);

    Forecast {
      asked: Unix(parsed.current.time),
      now,
      hours,
      days,
    }
  }))
}

fn now(block: &CurrentReply, offset: i64) -> Result<Option<Now>, Never> {
  let at = LocalTime(block.time.within_limits_add(offset));
  let Ok(temperature) = degrees(Some(&block.temperature_2m));
  let Ok(feels_like) = degrees(Some(&block.apparent_temperature));
  let Ok(humidity) = percent(Some(&block.relative_humidity_2m));
  let Ok(wind) = speed(&block.wind_speed_10m);
  let Ok(code) = fitted(block.weather_code);

  Ok(match (temperature, feels_like, humidity, wind) {
    (Some(temperature_2), Some(feels_like_2), Some(humidity_2), Some(wind_2)) => Some(Now {
      at,
      temperature: temperature_2,
      feels_like: feels_like_2,
      humidity: humidity_2,
      wind: wind_2,
      code,
    }),
    _ => None,
  })
}

fn hours(block: &HourlyReply, offset: i64) -> Result<Vec<Hour>, Never> {
  Ok(
    block
      .time
      .iter()
      .zip(block.temperature_2m.iter())
      .zip(block.precipitation_probability.iter())
      .zip(block.weather_code.iter())
      .flat_map(|(((&unix, temperature), rain), &weather_code)| {
        let Ok(at) = time(unix, offset);
        let Ok(warmth) = degrees(temperature.as_ref());
        let Ok(probability) = percent(rain.as_ref());
        let Ok(code) = code(weather_code);

        match (at, warmth) {
          (Some(local), Some(temperature_2)) => Some(Hour {
            at: local,
            temperature: temperature_2,
            rain: probability,
            code,
          }),
          (None, _) | (_, None) => None,
        }
      })
      .collect(),
  )
}

fn days(block: &DailyReply, offset: i64) -> Result<Vec<Day>, Never> {
  Ok(
    block
      .time
      .iter()
      .zip(block.weather_code.iter())
      .zip(block.temperature_2m_min.iter())
      .zip(block.temperature_2m_max.iter())
      .zip(block.precipitation_probability_max.iter())
      .flat_map(|((((&unix, &weather_code), low), high), rain)| {
        let Ok(at) = time(unix, offset);
        let Ok(code) = code(weather_code);
        let Ok(lowest) = degrees(low.as_ref());
        let Ok(highest) = degrees(high.as_ref());
        let Ok(probability) = percent(rain.as_ref());

        match (at, code, lowest, highest) {
          (Some(local), Some(wmo), Some(low_2), Some(high_2)) => Some(Day {
            at: local,
            code: wmo,
            low: low_2,
            high: high_2,
            rain: probability,
          }),
          _ => None,
        }
      })
      .collect(),
  )
}

fn from_midnight(hours: Vec<Hour>, now: LocalTime) -> Result<Vec<Hour>, Never> {
  let midnight = LocalTime(now.0.within_limits_subtract(now.0.rem_euclid(DAY)));

  Ok(
    hours
      .into_iter()
      .reject(|hour| hour.at < midnight)
      .collect(),
  )
}

fn time(said: Option<i64>, offset: i64) -> Result<Option<LocalTime>, Never> {
  Ok(said.map(|unix| LocalTime(unix.within_limits_add(offset))))
}

fn degrees(said: Option<&Number>) -> Result<Option<Degrees>, Never> {
  Ok(said.and_then(Number::as_f64).map(|number| {
    let Ok(whole) = whole_i32(number);

    Degrees(whole)
  }))
}

fn percent(said: Option<&Number>) -> Result<Option<Percent>, Never> {
  let Ok(full) = Percent::FULL.get();
  let bounds = 0.0..=f64::from(full);

  match said
    .and_then(Number::as_f64)
    .reject(|value| !bounds.contains(value))
  {
    Some(number) => {
      let Ok(whole) = whole_u8(number);
      Percent::of(whole)
    }
    None => Ok(None),
  }
}

fn speed(said: &Number) -> Result<Option<KilometersPerHour>, Never> {
  Ok(said.as_f64().map(|number| {
    let Ok(whole) = whole_u32(number);

    KilometersPerHour(whole)
  }))
}

fn code(said: Option<u64>) -> Result<Option<u32>, Never> {
  Ok(said.map(|number| {
    let Ok(wmo) = fitted(number);

    wmo
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_device_geolocation::{Latitude, Longitude};
  use std::error::Error;

  const ANSWER: &str = r#"{
        "latitude": 50.85,
        "longitude": 4.35,
        "generationtime_ms": 0.2,
        "elevation": 47.0,
        "timezone": "Europe/Brussels",
        "timezone_abbreviation": "GMT+2",
        "utc_offset_seconds": 7200,
        "current_units": {"time": "unixtime", "interval": "seconds", "temperature_2m": "°C"},
        "hourly_units": {"temperature_2m": "°C"},
        "daily_units": {"temperature_2m_min": "°C"},
        "current": {"time": 1790151300, "interval": 900, "temperature_2m": 17.6, "apparent_temperature": 16.2,
                    "relative_humidity_2m": 71, "wind_speed_10m": 12.4, "weather_code": 2},
        "hourly": {"time": [1790143200, 1790146800, 1790150400, 1790154000],
                   "temperature_2m": [15.0, 16.4, 17.6, null],
                   "precipitation_probability": [0, 5, null, 20],
                   "weather_code": [0, 1, 2, 3]},
        "daily": {"time": [1790114400, 1790200800],
                  "weather_code": [2, 61],
                  "temperature_2m_min": [11.2, 9.8],
                  "temperature_2m_max": [19.5, 14.1],
                  "precipitation_probability_max": [10, 80]}
    }"#;

  fn forecast() -> Result<Forecast, Box<dyn Error>> {
    let Ok(read) = read(ANSWER);

    let forecast = read.ok_or("the answer should have been read")?;

    Ok(forecast)
  }

  #[test]
  fn invalid_percentages_are_absent_before_rounding() -> Result<(), Box<dyn Error>> {
    for invalid in ["-0.1", "100.1", "255"] {
      let value = invalid.parse::<Number>()?;
      assert_eq!(percent(Some(&value)), Ok(None));
    }

    let valid = "99.6".parse::<Number>()?;
    assert_eq!(percent(Some(&valid)), Percent::of(100));
    Ok(())
  }

  #[test]
  fn the_temperature_now_is_rounded_to_a_whole_degree() -> Result<(), Box<dyn Error>> {
    let Forecast { now, .. } = forecast()?;

    assert_eq!(now.temperature, Degrees(18));
    assert_eq!(now.feels_like, Degrees(16));
    assert_eq!(now.humidity.get(), Ok(71));
    assert_eq!(now.wind, KilometersPerHour(12));
    assert_eq!(now.code, 2);

    Ok(())
  }

  #[test]
  fn the_hours_start_at_midnight_and_skip_what_has_no_temperature() -> Result<(), Box<dyn Error>>
  {
    let Forecast { hours, .. } = forecast()?;
    let temperatures: Vec<Degrees> = hours.iter().map(|hour| hour.temperature).collect();

    assert_eq!(temperatures, vec![Degrees(15), Degrees(16), Degrees(18)]);
    assert_eq!(
      hours.get(2).map(|hour| (hour.rain, hour.code)),
      Some((None, Some(2)))
    );

    Ok(())
  }

  #[test]
  fn a_time_is_read_on_the_place_own_clock() -> Result<(), Box<dyn Error>> {
    let Forecast { now, .. } = forecast()?;

    assert_eq!(now.at.hour(), Ok(10));
    assert_eq!(now.at.weekday(), Ok(Weekday::Wednesday));

    Ok(())
  }

  #[test]
  fn the_days_keep_their_low_their_high_and_their_chance_of_rain() -> Result<(), Box<dyn Error>> {
    let Forecast { days, .. } = forecast()?;

    let second = days.get(1).cloned();
    let Ok(expected) = Percent::of(80);

    assert_eq!(
      second.map(|day| (day.low, day.high, day.rain, day.code)),
      Some((Degrees(10), Degrees(14), expected, 61))
    );
    assert_eq!(
      days.first().map(|day| day.at.weekday()),
      Some(Ok(Weekday::Wednesday))
    );

    Ok(())
  }

  #[test]
  fn a_forecast_is_fresh_for_half_an_hour_after_the_moment_it_describes()
  -> Result<(), Box<dyn Error>> {
    let forecast = forecast()?;

    assert_eq!(
      forecast.freshness(Unix(1_790_151_300_i64.within_limits_add(1_740))),
      Ok(Freshness::Fresh)
    );
    assert_eq!(
      forecast.freshness(Unix(1_790_151_300_i64.within_limits_add(1_800))),
      Ok(Freshness::Stale)
    );

    Ok(())
  }

  #[test]
  fn a_kept_answer_is_read_back_as_the_same_forecast() -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("weather"),
    )?;
    let Ok(at) = kept_at(&folder);
    let expected = forecast()?;

    let Ok(()) = Local.store(&at, ANSWER);

    assert_eq!(read_cache(&at).run(&mut Local), Ok(Some(expected)));
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &folder,
    ))?;
    assert_eq!(read_cache(&at).run(&mut Local), Ok(None));

    Ok(())
  }

  struct CacheHome;

  impl Locations for CacheHome {
    fn variable(&mut self, _name: &str) -> Result<Option<std::ffi::OsString>, Never> {
      Ok(None)
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      assert_eq!(name, "XDG_CACHE_HOME");

      Ok(Some("/weather-cache".to_string()))
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _at: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  #[derive(Default)]
  struct OfflineWeather {
    reads: u32,
    requests: u32,
  }

  impl Cache for OfflineWeather {
    fn load(&mut self, at: &Path) -> Result<Stored, Never> {
      assert_eq!(at, Path::new("/weather-cache/console/forecast.json"));
      self.reads = self.reads.within_limits_add(1);

      Ok(Stored::Text(ANSWER.to_string()))
    }

    fn store(&mut self, _at: &Path, _reply: &str) -> Result<(), Never> {
      Ok(())
    }

    fn forget(&mut self, _at: &Path) -> std::io::Result<()> {
      Ok(())
    }
  }

  impl Service for OfflineWeather {
    fn answer(&mut self, address: &str) -> Result<String, FetchError> {
      assert!(address.contains("latitude=50.8500"), "{address}");
      self.requests = self.requests.within_limits_add(1);

      let fault = std::io::Error::from(std::io::ErrorKind::NotConnected);

      Err(FetchError::NotAsked(fault))
    }
  }

  #[test]
  fn refresh_uses_a_fresh_cache_and_rereads_a_stale_cache_when_offline()
  -> Result<(), Box<dyn Error>> {
    let expected = forecast()?;
    let requested = expected.asked;
    let expired = Unix(requested.0.within_limits_add(FRESH_FOR.0));
    let locate = |lookups: &mut u32| {
      *lookups = lookups.within_limits_add(1);

      Ok(Coordinates {
        latitude: Latitude(50.85),
        longitude: Longitude(4.35),
      })
    };
    let mut services = (CacheHome, OfflineWeather::default(), 0);

    let fresh = refresh(requested, locate).run(&mut services);
    assert_eq!(fresh.as_ref().map_err(ToString::to_string), Ok(&expected));
    assert_eq!(
      (services.1.reads, services.1.requests, services.2),
      (1, 0, 0)
    );

    let stale = refresh(expired, locate).run(&mut services);
    assert_eq!(stale.as_ref().map_err(ToString::to_string), Ok(&expected));
    assert_eq!(
      (services.1.reads, services.1.requests, services.2),
      (3, 1, 1)
    );

    Ok(())
  }

  #[test]
  fn an_answer_missing_a_part_is_no_forecast() {
    assert_eq!(read(""), Ok(None));
    assert_eq!(read(r#"{"error":true,"reason":"out of range"}"#), Ok(None));
    assert_eq!(read(&ANSWER.replace("\"daily\"", "\"weekly\"")), Ok(None));
    assert_eq!(
      read(&ANSWER.replace("utc_offset_seconds", "offset")),
      Ok(None)
    );
  }

  #[test]
  fn the_question_asks_for_times_the_place_can_read() {
    let Ok(asked) = request_url(&Coordinates {
      latitude: Latitude(50.85),
      longitude: Longitude(4.35),
    });

    assert!(asked.contains("latitude=50.8500"), "{asked}");
    assert!(asked.contains("timezone=auto"), "{asked}");
    assert!(asked.contains("timeformat=unixtime"), "{asked}");
  }
}
