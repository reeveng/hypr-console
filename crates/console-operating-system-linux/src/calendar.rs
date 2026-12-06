//! The local calendar and date reported by Linux userland in the user's locale.

use std::io::{self, Seek, Write};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_time::{Date, UnixTime, WallClock};

use crate::Effect;
use crate::program_runtime::commands::{CaptureBudget, capture_command};

const CALENDAR_CAPTURE: CaptureBudget = CaptureBudget {
  time: Duration::from_secs(10),
  stdout_bytes: 8 * 1024 * 1024,
  stderr_bytes: 64 * 1024,
};

#[derive(Clone, Copy)]
pub struct LinuxClock;

impl WallClock for LinuxClock {
  #[cfg_attr(
    all(not(test), dylint_lib = "explicit039_no_reading_the_clock"),
    expect(
      explicit039_no_reading_the_clock,
      reason = "this is the Linux provider for wall-clock observations"
    )
  )]
  fn now(&self) -> Result<UnixTime, Never> {
    from_system_time(SystemTime::now())
  }
}

pub fn from_system_time(when: SystemTime) -> Result<UnixTime, Never> {
  Ok(match when.duration_since(UNIX_EPOCH) {
    Ok(duration) => UnixTime::SinceEpoch(duration),
    Err(before) => UnixTime::BeforeEpoch(before.duration()),
  })
}

pub struct Month {
  pub year: i32,
  pub number: i32,
}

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

#[must_use]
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

#[must_use]
pub fn formatted<ServiceProvider: Service>(
  format: &str,
) -> impl Effect<String, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.formatted(format)
}

#[must_use]
pub fn format_dates<ServiceProvider: Service>(
  dates: impl IntoIterator<Item = String>,
  format: &str,
) -> impl Effect<String, io::Error, ServiceProvider> {
  move |service: &mut ServiceProvider| service.format_dates(dates, format)
}

#[must_use]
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

  match result.status.success().then_some(()) {
    Some(()) => String::from_utf8(result.stdout).map_err(io::Error::other),
    None => {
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

  match result.status.success().then_some(()) {
    Some(()) => String::from_utf8(result.stdout).map_err(io::Error::other),
    None => Err(io::Error::other(format!(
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
