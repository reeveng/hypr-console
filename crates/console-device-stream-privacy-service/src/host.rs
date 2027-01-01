//! Desktop providers supplied when the stream privacy service starts.

use std::io;
use std::process::Stdio;
use console_operating_system_waiting::clock::Instant;

use console_bus_freedesktop::connection::{Connector, LocalBus};
use console_operating_system_atomic_writes::Writer;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, Program};
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::MonotonicClock;
use console_device_default_applications::{LocalDesktopPreferences, browsers};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use crate::obs::{LocalLogFiles, LogFiles};

pub(crate) trait Host {
  type Places: Locations;
  type Files: LogFiles<Files: Writer>;
  type Session: Connector;
  type Time: MonotonicClock<Instant = Instant>;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn session(&mut self) -> (&mut Self::Session, &Self::Time);

  fn open_private_window(&mut self) -> io::Result<()>;
}

pub(crate) struct LocalHost {
  places: LocalPlaces,
  files: LocalLogFiles,
  bus: LocalBus,
  clock: SystemMonotonicClock,
}

impl Default for LocalHost {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      files: LocalLogFiles::default(),
      bus: LocalBus,
      clock: SystemMonotonicClock,
    }
  }
}

impl Host for LocalHost {
  type Places = LocalPlaces;
  type Files = LocalLogFiles;
  type Session = LocalBus;
  type Time = SystemMonotonicClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn session(&mut self) -> (&mut Self::Session, &Self::Time) {
    (&mut self.bus, &self.clock)
  }

  fn open_private_window(&mut self) -> io::Result<()> {
    let arguments = LocalDesktopPreferences::run(browsers::private_window())?;
    let Ok(mut service) = Program::SystemdRun.command();
    service
      .args([
        "--user",
        "--quiet",
        "--collect",
        "--expand-environment=no",
        "--service-type=exec",
        "--",
      ])
      .args(arguments)
      .stdin(Stdio::null());
    let status = console_program_lifetime::wait_for_exit().run(&mut service)?;

    match status.code() {
      Some(0) => Ok(()),
      Some(_) | None => Err(io::Error::other(format!(
        "browser launch exited with {status}"
      ))),
    }
  }
}
