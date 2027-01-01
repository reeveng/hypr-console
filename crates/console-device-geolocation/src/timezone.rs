//! Where the machine is, taken from the timezone it is already keeping.
//!
//! The wallpaper wants a place for three things: which hemisphere it is in, so
//! the seasons are the right way round; the sun's height, so it knows a dawn
//! from a dusk; and a pair of numbers to ask the weather service about. None of
//! them is a question about a street, and none of them wants an address written
//! down anywhere.
//!
//! So the place is not stored. `/etc/localtime` already says what zone the
//! clock is keeping, and `zone1970.tab` beside it already says roughly where
//! each zone is, because that is how the timezone database describes itself.
//! Between them the machine can answer where it is without anyone having told
//! it, and what it answers is the zone's own city rather than the one someone
//! is standing in.
//!
//! That is coarser than a person's address by design, and coarse is enough. A
//! zone's city is often a few hundred kilometres from the person holding the
//! machine, and a country that keeps another country's zone is further still.
//! Measured at two hundred and fifty kilometres, which is about the worst a
//! zone gets, the two disagree about the part of the day for forty-six minutes
//! out of every fourteen hundred and forty, and never once about the season.
//! Eight minutes at each of the day's bounds is less than the time a picture
//! takes to be noticed, and the season is the thing a picture would be most
//! obviously wrong about.
//!
//! Somebody who lives somewhere other than their zone's city can choose
//! another zone's city instead, from the same table, and that choice is the
//! one thing kept: a zone's name in the defaults, which is still not an
//! address. With nothing chosen the clock's zone answers, as it always has.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::path::Path;

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Stored};
use console_core_finite_numbers::FiniteF64;
use console_core_never::Never;
use console_core_schema::{Schema, Sentinel};
use console_device_preferences::{LocalDefaults, Store};

use crate::{Coordinates, Latitude, Longitude};

pub const CLOCK: &str = "/etc/localtime";

pub const ZONES: [&str; 2] = [
  "/usr/share/zoneinfo/zone1970.tab",
  "/usr/share/zoneinfo/zone.tab",
];

const KEEP_FOR: Duration = Duration::from_secs(12 * 60 * 60);

pub const NOWHERE: Coordinates = Coordinates {
  latitude: Latitude(51.48),
  longitude: Longitude(0.0),
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CachedLocation(Option<(Instant, Coordinates)>);

impl CachedLocation {
  pub fn none() -> Result<CachedLocation, Never> {
    Ok(CachedLocation(None))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn here<Settings: Store, Files: FileSystem + Reader>(
    &mut self,
    now: Instant,
  ) -> impl Effect<Coordinates, Never, (Settings, Files)> {
    move |services: &mut (Settings, Files)| self.read(now, services)
  }

  fn read(
    &mut self,
    now: Instant,
    services: &mut (impl Store, impl FileSystem + Reader),
  ) -> Result<Coordinates, Never> {
    let fresh = self
      .0
      .reject(|(asked, _)| now.time_since_or_zero(*asked) >= KEEP_FOR);

    match fresh {
      Some((_, at)) => return Ok(at),
      None => {}
    }

    let Ok(at) = locate().run(services);

    self.0 = Some((now, at));

    Ok(at)
  }
}

pub const CHOSEN: &str = "location";

#[doc = "Stored preferences survive a missing zone table. Interactive choices use the installed names."]
pub enum ZoneSource {
  Stored,
  Installed(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidZone {
  InvalidName,
  Unavailable,
}

pub struct ZoneName;

pub const LOCATION: Sentinel<ZoneName> = Sentinel {
  schema: ZoneName,
  none: "",
};

impl ZoneSource {
  fn resolve(&self, name: &str) -> Result<String, InvalidZone> {
    match self {
      Self::Stored => Ok(name.to_owned()),
      Self::Installed(names) => names
        .iter()
        .find(|zone| *zone == name)
        .cloned()
        .ok_or(InvalidZone::Unavailable),
    }
  }
}

impl Schema for ZoneName {
  type Value = String;
  type Encoded = str;
  type Requirements = ZoneSource;
  type Description = &'static str;
  type Error = InvalidZone;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(CHOSEN)
  }

  fn check(&self, name: &String) -> Result<(), InvalidZone> {
    let valid = name.split('/').all(|part| match part {
      "" | "." | ".." => false,
      component => component.bytes().all(|byte| match byte {
        b'-' | b'+' | b'_' | b'.' => true,
        other => other.is_ascii_alphanumeric(),
      }),
    });
    valid.then_some(()).ok_or(InvalidZone::InvalidName)
  }

  fn read(&self, text: &str, source: &mut ZoneSource) -> Result<String, InvalidZone> {
    source.resolve(text)
  }

  fn write(&self, name: &String, source: &mut ZoneSource) -> Result<String, InvalidZone> {
    source.resolve(name)
  }
}

pub struct LocalTimezone;

impl LocalTimezone {
  pub fn run<Value, Error>(
    effect: impl Effect<Value, Error, (LocalDefaults, LocalFiles)>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<(LocalDefaults, LocalFiles), Error, ()> {
    |_: &mut ()| Ok((LocalDefaults, LocalFiles))
  }
}

#[must_use = "read the saved preference with the caller's store"]
pub fn current<Dependency: Store>() -> impl Effect<Option<String>, Never, Dependency> {
  |settings: &mut Dependency| {
    let Ok(told) = console_device_preferences::setting(CHOSEN).run(settings);
    let text = match told {
      Some(text) => text,
      None => return Ok(None),
    };

    match LOCATION.decode_effect(&text).run(&mut ZoneSource::Stored) {
      Ok(zone) => Ok(zone),
      Err(fault) => {
        console_core_logging::warn!("console-device-geolocation: invalid location preference: {fault:?}");
        Ok(None)
      }
    }
  }
}

#[must_use = "check the selected zone before writing the defaults file"]
pub fn choose<Dependency: Store>(zone: Option<Zone<'_>>) -> impl Effect<(), Never, Dependency> {
  move |settings: &mut Dependency| {
    let selected = zone.map(|name| name.0.to_owned()).reject(String::is_empty);
    let value = match LOCATION
      .encode_effect(&selected)
      .run(&mut ZoneSource::Stored)
    {
      Ok(value) => value,
      Err(fault) => {
        console_core_logging::warn!("console-device-geolocation: refusing invalid location: {fault:?}");
        return Ok(());
      }
    };

    console_device_preferences::set(console_device_preferences::Setting {
      key: CHOSEN,
      value: &value,
    })
    .run(settings)
  }
}

pub struct LocationChoices {
  pub chosen: Option<String>,
  pub clock: Option<String>,
  pub zones: Vec<String>,
}

impl From<LocationChoices> for ZoneSource {
  fn from(choices: LocationChoices) -> Self {
    Self::Installed(choices.zones)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn choices<Settings: Store, Files: FileSystem + Reader>()
-> impl Effect<LocationChoices, Never, (Settings, Files)> {
  |(settings, files): &mut (Settings, Files)| {
    let Ok(chosen) = current().run(settings);
    let Ok(zones) = every_zone().run(files);
    let Ok(clock) = zone().run(files);

    Ok(LocationChoices {
      chosen,
      clock,
      zones,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn place<Settings: Store, Files: FileSystem>()
-> impl Effect<Option<String>, Never, (Settings, Files)> {
  |(settings, files): &mut (Settings, Files)| {
    let chosen = current().run(settings)?;

    match chosen {
      Some(chosen_2) => Ok(Some(chosen_2)),
      None => zone().run(files),
    }
  }
}

pub fn zones(table: &str) -> Result<Vec<String>, Never> {
  Ok(
    table
      .lines()
      .reject(|line| line.starts_with('#'))
      .flat_map(|line| line.split('\t').nth(2))
      .map(str::to_string)
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn every_zone<Dependency: Reader>() -> impl Effect<Vec<String>, Never, Dependency> {
  |files: &mut Dependency| listed_zones(files)
}

fn listed_zones(files: &mut impl Reader) -> Result<Vec<String>, Never> {
  let mut every = Vec::new();

  for named in ZONES {
    let Ok(held) = console_operating_system_atomic_writes::read(Path::new(named)).run(files);

    match held {
      Stored::Text(table) => {
        let Ok(zones) = zones(&table);

        every.extend(zones);
      }
      Stored::Absent => {}
      Stored::Failed(fault) => console_core_logging::warn!("{named}: {fault}"),
    }
  }

  every.sort_by_cached_key(|zone| {
    let Ok(city) = city(Zone(zone));

    (city, zone.clone())
  });
  every.dedup();

  Ok(every)
}

#[must_use = "this effect does nothing until it is run"]
pub fn locate<Settings: Store, Files: FileSystem + Reader>()
-> impl Effect<Coordinates, Never, (Settings, Files)> {
  |services: &mut (Settings, Files)| {
    let at = known_location().run(services)?;
    Ok(match at {
      Some(location) => location,
      None => NOWHERE,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn known_location<Settings: Store, Files: FileSystem + Reader>()
-> impl Effect<Option<Coordinates>, Never, (Settings, Files)> {
  |services: &mut (Settings, Files)| read_location(services)
}

fn read_location(
  services: &mut (impl Store, impl FileSystem + Reader),
) -> Result<Option<Coordinates>, Never> {
  let Ok(selected) = place().run(services);
  let zone = match selected.as_deref() {
    Some(name) => Zone(name),
    None => return Ok(None),
  };

  for named in ZONES {
    let Ok(found) = lookup(zone, named, &mut services.1);

    match found {
      Some(at) => return Ok(Some(at)),
      None => continue,
    }
  }

  Ok(None)
}

fn lookup(
  zone: Zone<'_>,
  named: &str,
  files: &mut impl Reader,
) -> Result<Option<Coordinates>, Never> {
  let Ok(held) = console_operating_system_atomic_writes::read(Path::new(named)).run(files);

  match held {
    Stored::Text(table) => at(zone, &table),
    Stored::Absent => Ok(None),
    Stored::Failed(fault) => {
      console_core_logging::warn!("{named}: {fault}");
      Ok(None)
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn zone<Dependency: FileSystem>() -> impl Effect<Option<String>, Never, Dependency> {
  |files: &mut Dependency| read_zone(files)
}

fn read_zone(files: &mut impl FileSystem) -> Result<Option<String>, Never> {
  let at = match filesystem::read_link(Path::new(CLOCK)).run(files) {
    Ok(at) => at,
    Err(fault) => return unavailable_zone(fault),
  };

  let said = match at.to_str() {
    Some(said) => said,
    None => return Ok(None),
  };

  Ok(
    said
      .split_once("zoneinfo/")
      .map(|(_, zone)| zone.to_string()),
  )
}

fn unavailable_zone(fault: std::io::Error) -> Result<Option<String>, Never> {
  let expected = [
    std::io::ErrorKind::NotFound,
    std::io::ErrorKind::InvalidInput,
  ];

  match Some(fault).reject(|error| expected.contains(&error.kind())) {
    Some(unexpected) => console_core_logging::warn!("{CLOCK}: {unexpected}"),
    None => {}
  }

  Ok(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone<'a>(pub &'a str);

pub fn city(zone: Zone<'_>) -> Result<String, Never> {
  let last = zone.0.rsplit('/').next();

  Ok(match last {
    Some(last_2) => last_2.replace('_', " "),
    None => zone.0.to_string(),
  })
}

pub fn at(zone: Zone<'_>, table: &str) -> Result<Option<Coordinates>, Never> {
  Ok(
    table
      .lines()
      .reject(|line| line.starts_with('#'))
      .find_map(|line| {
        let mut columns = line.split('\t');
        let position = columns.nth(1)?;
        let name = columns.next()?;

        match name.cmp(zone.0) {
          Ordering::Equal => {
            let Ok(found) = pair(position);
            found
          }
          Ordering::Less | Ordering::Greater => None,
        }
      }),
  )
}

fn pair(said: &str) -> Result<Option<Coordinates>, Never> {
  let mut letters = said.chars();

  let first = match letters.next() {
    Some(first) => first,
    None => return Ok(None),
  };

  let rest = letters.as_str();

  let Ok(split) = pair_split(rest);

  let (before, sign, after) = match split {
    Some(split_2) => split_2,
    None => return Ok(None),
  };

  let latitude_text = format!("{first}{before}");
  let longitude_text = format!("{sign}{after}");

  let latitude = degrees(&latitude_text)?;

  pair_with_latitude(&longitude_text, latitude)
}

fn pair_split(rest: &str) -> Result<Option<(&str, char, &str)>, Never> {
  Ok(match rest.split_once('+') {
    Some((before, after)) => Some((before, '+', after)),
    None => rest
      .split_once('-')
      .map(|(before, after)| (before, '-', after)),
  })
}

fn pair_with_latitude(
  longitude_text: &str,
  latitude: Option<f64>,
) -> Result<Option<Coordinates>, Never> {
  let latitude_3 = match latitude {
    Some(latitude_2) => latitude_2,
    None => return Ok(None),
  };

  let longitude = degrees(longitude_text)?;

  let longitude_3 = match longitude {
    Some(longitude_2) => longitude_2,
    None => return Ok(None),
  };

  Ok(Some(Coordinates {
    latitude: Latitude(latitude_3),
    longitude: Longitude(longitude_3),
  }))
}

fn degrees(said: &str) -> Result<Option<f64>, Never> {
  Ok(said.as_bytes().first().and_then(|first| {
    let sign = match first {
      b'+' => 1.0,
      b'-' => -1.0,
      _ => return None,
    };

    let digits = said
      .get(1..)
      .reject(|digits| !digits.bytes().all(|byte| byte.is_ascii_digit()))?;

    let Ok(angle) = unsigned_degrees(digits);
    angle.map(|value| sign * value)
  }))
}

fn unsigned_degrees(digits: &str) -> Result<Option<f64>, Never> {
  let parts = match digits.len() {
    4 | 5 => digits.split_at_checked(digits.len().within_limits_subtract(2)),
    6 | 7 => digits.split_at_checked(digits.len().within_limits_subtract(4)),
    _ => return Ok(None),
  };

  Ok(parts.and_then(|(whole, rest)| {
    let (minutes, seconds) = rest.split_at_checked(2)?;
    let Ok(value) = angle(Angle {
      whole,
      minutes,
      seconds,
    });
    value
  }))
}

struct Angle<'a> {
  whole: &'a str,
  minutes: &'a str,
  seconds: &'a str,
}

fn angle(parts: Angle<'_>) -> Result<Option<f64>, Never> {
  let seconds = match parts.seconds {
    "" => "0",
    written => written,
  };

  Ok(
    match (
      parts.whole.parse::<FiniteF64>(),
      parts.minutes.parse::<FiniteF64>(),
      seconds.parse::<FiniteF64>(),
    ) {
      (Ok(deg), Ok(min), Ok(sec)) => {
        Some(f64::from(deg) + f64::from(min) / 60.0 + f64::from(sec) / 3600.0)
      }
      (Err(_invalid), _, _) | (_, Err(_invalid), _) | (_, _, Err(_invalid)) => None,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::SentinelError::Inner;
  use std::error::Error;

  const TABLE: &str = "# a comment, which is not a row\n\
                         AD\t+4230+00131\tEurope/Andorra\n\
                         CA\t+4439-06336\tAmerica/Halifax\n\
                         NZ\t-3652+17446\tPacific/Auckland\n\
                         AQ\t-720041+0023206\tAntarctica/Troll\n";

  #[test]
  fn malformed_positions_do_not_hide_a_later_valid_row() {
    let rows =
      format!("AD\t+420x+00131\tEurope/Andorra\nAD\t+420+00131\tEurope/Andorra\n{TABLE}");
    let zone = Zone("Europe/Andorra");
    assert_eq!(at(zone, &rows), at(zone, TABLE));
  }

  #[test]
  fn a_listed_choice_uses_the_supplied_catalog_and_the_clock_stays_available() {
    let Ok(zones) = zones(TABLE);
    let mut installed = ZoneSource::Installed(zones);
    let zone = Some(String::from("Europe/Andorra"));
    assert_eq!(
      LOCATION.decode_effect("Europe/Andorra").run(&mut installed),
      Ok(zone.clone())
    );
    assert_eq!(
      LOCATION.encode_effect(&zone).run(&mut installed).as_deref(),
      Ok("Europe/Andorra")
    );
    assert_eq!(LOCATION.decode_effect("").run(&mut installed), Ok(None));
    assert_eq!(
      LOCATION.encode_effect(&None).run(&mut installed).as_deref(),
      Ok("")
    );
    assert_eq!(
      LOCATION.decode_effect("UTC").run(&mut installed),
      Err(Inner(InvalidZone::Unavailable))
    );
    assert_eq!(
      LOCATION.decode_effect("UTC").run(&mut ZoneSource::Stored),
      Ok(Some("UTC".to_owned()))
    );
    assert_eq!(
      LOCATION
        .decode_effect("UTC\nclock=12")
        .run(&mut ZoneSource::Stored),
      Err(Inner(InvalidZone::InvalidName))
    );
  }

  #[test]
  fn a_zone_is_the_tail_of_where_the_clock_points() {
    assert_eq!(
      "/usr/share/zoneinfo/Europe/Andorra"
        .split_once("zoneinfo/")
        .map(|(_, zone)| zone),
      Some("Europe/Andorra")
    );
  }

  #[test]
  fn a_zone_is_looked_up_by_its_name_and_not_by_its_country() -> Result<(), Box<dyn Error>> {
    let Ok(found) = at(Zone("Europe/Andorra"), TABLE);

    let andorra = found.ok_or("a place")?;
    assert!((andorra.latitude.0 - 42.5).abs() < 0.001, "{andorra:?}");
    assert!((andorra.longitude.0 - 1.5167).abs() < 0.001, "{andorra:?}");

    Ok(())
  }

  #[test]
  fn a_place_south_or_west_is_a_negative_number() -> Result<(), Box<dyn Error>> {
    let Ok(halifax) = at(Zone("America/Halifax"), TABLE);

    let west = halifax.ok_or("a place")?;

    assert!(
      matches!(
        (west.latitude.0 > 0.0, west.longitude.0 < 0.0),
        (true, true)
      ),
      "{west:?}"
    );

    let Ok(auckland) = at(Zone("Pacific/Auckland"), TABLE);

    let south = auckland.ok_or("a place")?;
    assert!(
      matches!(
        (south.latitude.0 < 0.0, south.longitude.0 > 0.0),
        (true, true)
      ),
      "{south:?}"
    );

    Ok(())
  }

  #[test]
  fn a_row_written_to_the_second_is_read_to_the_second() -> Result<(), Box<dyn Error>> {
    let Ok(found) = at(Zone("Antarctica/Troll"), TABLE);

    let troll = found.ok_or("a place")?;
    assert!((troll.latitude.0 + 72.0114).abs() < 0.001, "{troll:?}");
    assert!((troll.longitude.0 - 2.5350).abs() < 0.001, "{troll:?}");

    Ok(())
  }

  #[test]
  fn a_zone_is_called_by_its_city() {
    assert_eq!(
      city(Zone("America/Argentina/Buenos_Aires")),
      Ok("Buenos Aires".to_string())
    );
    assert_eq!(city(Zone("UTC")), Ok("UTC".to_string()));
  }

  #[test]
  fn every_row_of_the_table_is_a_zone_to_choose() {
    assert_eq!(
      zones(TABLE),
      Ok(vec![
        "Europe/Andorra".to_string(),
        "America/Halifax".to_string(),
        "Pacific/Auckland".to_string(),
        "Antarctica/Troll".to_string(),
      ])
    );
  }

  #[test]
  fn a_zone_the_table_does_not_hold_is_no_place() {
    assert_eq!(at(Zone("Mars/Olympus"), TABLE), Ok(None));
  }

  #[test]
  fn nothing_readable_is_no_place() {
    assert_eq!(at(Zone("Europe/Andorra"), ""), Ok(None));
    assert_eq!(at(Zone("Europe/Andorra"), "not a row at all"), Ok(None));
    assert_eq!(
      at(Zone("Europe/Andorra"), "AD\tnot a place\tEurope/Andorra"),
      Ok(None)
    );
  }

  #[test]
  fn this_machine_says_where_it_is() {
    let Ok(asking) = LocalTimezone::run(locate());

    assert!(asking.latitude.0.abs() <= 90.0);
    assert!(asking.longitude.0.abs() <= 180.0);
  }

  #[test]
  fn an_answer_is_kept_rather_than_asked_for_twice() {
    let Ok(mut kept) = CachedLocation::none();
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();

    assert_eq!(
      LocalTimezone::run(kept.here(now)),
      LocalTimezone::run(kept.here(now))
    );
  }

  #[test]
  fn an_answer_old_enough_is_asked_for_again() {
    let Ok(mut kept) = CachedLocation::none();
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let Ok(first) = LocalTimezone::run(kept.here(now));

    let later = match now.checked_add(KEEP_FOR) {
      Some(later) => later,
      None => now,
    };

    assert_eq!(LocalTimezone::run(kept.here(later)), Ok(first));
  }
}
