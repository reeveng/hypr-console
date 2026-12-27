//! The local calendar and date reported by Linux userland in the user's locale.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;
use std::io::{self, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::process::Stdio;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_processes::commands::{CaptureBudget, capture_command};
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;
use console_operating_system_calendar::{Calendar, Date, Grid};

mod grid;

pub use console_operating_system_calendar::Month;

const CALENDAR_CAPTURE: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(10),
  stdout_bytes: 8 * 1024 * 1024,
  stderr_bytes: 64 * 1024,
};

#[doc = "Linux userland date formatting and raw calendar command output."]
pub trait Service {
  fn formatted(&mut self, format: &str) -> io::Result<String>;

  fn format_dates(
    &mut self,
    dates: impl IntoIterator<Item = String>,
    format: &str,
  ) -> io::Result<String>;

  fn month(&mut self, at: Month) -> io::Result<String>;
}

pub struct Local;

#[doc = "A local minute is reusable only while the system time zone file is unchanged."]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Minute {
  minute: i64,
  zone: (u64, u64, i64, i64),
}

impl Minute {
  #[doc = "A custom TZ may have second-level offsets, so always ask date in that case."]
  fn cache_key() -> Result<Option<Self>, Never> {
    let Ok(custom) = LocalPlaces.variable("TZ");

    match custom {
      Some(_zone) => Ok(None),
      None => Ok(match Self::current() {
        Ok(minute) => Some(minute),
        Err(_unavailable_zone_metadata) => None,
      }),
    }
  }

  fn current() -> io::Result<Self> {
    use rustix::time::{ClockId, clock_gettime};

    let zone = LocalFiles::run(filesystem::metadata("/etc/localtime"))?;
    let now = clock_gettime(ClockId::Realtime);
    Ok(Self {
      minute: now.tv_sec.div_euclid(60),
      zone: (zone.dev(), zone.ino(), zone.ctime(), zone.ctime_nsec()),
    })
  }
}

thread_local! {
  static CURRENT: std::cell::Cell<Option<(Minute, Date)>> = const { std::cell::Cell::new(None) };
}

impl Calendar for Local {
  type Error = io::Error;

  fn today(&self) -> io::Result<Date> {
    let Ok(when) = Minute::cache_key();
    let cached = CURRENT.get().reject(|(minute, _)| Some(*minute) != when);

    match cached {
      Some((_, date)) => return Ok(date),
      None => {}
    }

    let day = today().run(&mut Self)?;
    let stable = when.reject(|before| !match Minute::current() {
      Ok(after) => *before == after,
      Err(_unavailable_zone_metadata) => false,
    });
    CURRENT.set(stable.map(|minute| (minute, day)));

    Ok(day)
  }

  fn grid(&self, at: Month) -> io::Result<Grid> {
    let printed = month(at).run(&mut Self)?;
    let Ok(grid) = grid::read(&printed);

    match grid.said.as_str() {
      "" => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "the month has no title",
      )),
      _titled => Ok(grid),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn today<ServiceProvider: Service>() -> impl Effect<Date, io::Error, ServiceProvider> {
  |service: &mut ServiceProvider| {
    let spoken = formatted("%Y %m %d").run(service)?;
    let Ok(date) = Date::from_words(&spoken);

    date.ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::InvalidData,
        "the current date was incomplete",
      )
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn formatted<ServiceProvider: Service>(
  format: &str,
) -> impl Effect<String, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.formatted(format)
}

#[must_use = "this effect does nothing until it is run"]
pub fn format_dates<ServiceProvider: Service>(
  dates: impl IntoIterator<Item = String>,
  format: &str,
) -> impl Effect<String, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.format_dates(dates, format)
}

#[must_use = "this effect does nothing until it is run"]
pub fn month<ServiceProvider: Service>(
  at: Month,
) -> impl Effect<String, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.month(at)
}

impl Service for Local {
  fn formatted(&mut self, format: &str) -> io::Result<String> {
    output(Program::Date, &[&format!("+{format}")])
  }

  fn format_dates(
    &mut self,
    dates: impl IntoIterator<Item = String>,
    format: &str,
  ) -> io::Result<String> {
    in_order(dates, format)
  }

  fn month(&mut self, at: Month) -> io::Result<String> {
    output(
      Program::Calendar,
      &[&at.number.to_string(), &at.year.to_string()],
    )
  }
}

fn in_order(dates: impl IntoIterator<Item = String>, format: &str) -> io::Result<String> {
  let Ok(mut command) = Program::Date.command();
  let descriptor =
    rustix::fs::memfd_create("console-calendar-dates", rustix::fs::MemfdFlags::CLOEXEC)?;
  let mut input = std::fs::File::from(descriptor);

  for date in dates {
    writeln!(input, "{date}")?;
  }

  input.rewind()?;

  command
    .args(["-f", "-", &format!("+{format}")])
    .stdin(Stdio::from(input));
  let result = capture_command(CALENDAR_CAPTURE).run(&mut command)?;

  match result.status.code() {
    Some(0) => String::from_utf8(result.stdout).map_err(io::Error::other),
    Some(_) | None => {
      let fault = String::from_utf8(result.stderr).map_err(io::Error::other)?;

      Err(io::Error::other(fault))
    }
  }
}

fn output(program: Program, arguments: &[&str]) -> io::Result<String> {
  let Ok(mut command) = program.command();
  command.args(arguments).stdin(Stdio::null());
  let result = capture_command(CALENDAR_CAPTURE).run(&mut command)?;
  let Ok(name) = program.name();

  match result.status.code() {
    Some(0) => String::from_utf8(result.stdout).map_err(io::Error::other),
    Some(_) | None => Err(io::Error::other(format!(
      "{name} exited with {}",
      result.status
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn batch_formatting_supplies_every_date_in_order() -> io::Result<()> {
    let dates = format_dates([String::from("@0"), String::from("@60")], "%s").run(&mut Local)?;

    assert_eq!(dates, "0\n60\n");

    Ok(())
  }
}
