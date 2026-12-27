//! Shared bus methods and location of the notification inbox.

use std::path::PathBuf;

use console_bus::cli;
use console_bus::messages::{Message, Whom};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_places::Locations;
use console_program_contract::Command;

use crate::reading::Inbox;
use crate::saying::{Effect, NotificationServices};

pub use console_events_client::bus::{APPLICATION, NOTIFICATIONS};

pub const AT: &str = "/org/freedesktop/Notifications";

pub const KEPT: &str = "notifications.json";

pub const WHERE: &str = "CONSOLE_NOTIFICATIONS_PATH";

pub const CLOSE_NOTIFICATION: &str = "CloseNotification";
pub const OPEN_NOTIFICATION: &str = "OpenNotification";
pub const CLEAR_ALL: &str = "ClearAll";
pub const QUIETEN: &str = "Quieten";
pub const QUIET_ON: &str = "QuietOn";
pub const QUIET_OFF: &str = "QuietOff";
pub const HOLD_QUIET: &str = "HoldQuiet";

pub fn hold_quiet(destination: &str) -> Result<Message, Never> {
  Message::call(&Whom {
    to: destination,
    at: AT,
    on: APPLICATION,
    calling: HOLD_QUIET,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn keeps<LocationService: Locations>(
  told: Option<&str>,
) -> impl Effect<PathBuf, Never, LocationService> {
  move |locations: &mut LocationService| match told
    .map(str::trim)
    .reject(|value| value.is_empty())
  {
    Some(value) => Ok(PathBuf::from(value)),
    None => {
      let Ok(under) = crate::saying::under().run(locations);

      Ok(under.join(KEPT))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn inbox_path<LocationService: Locations>() -> impl Effect<PathBuf, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(told) = locations.variable_text(WHERE);

    keeps(told.as_deref()).run(locations)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load_inbox<Services: NotificationServices>() -> impl Effect<Inbox, Never, Services> {
  |services: &mut Services| {
    let Ok(at) = inbox_path().run(services.locations());
    let Ok(read) = console_core_atomic_writes::read(&at).run(services.files());

    let value = match read {
      console_core_atomic_writes::Stored::Text(text) => text,
      console_core_atomic_writes::Stored::Absent => return Ok(Inbox::default()),
      console_core_atomic_writes::Stored::Failed(why) => {
        console_core_logging::warn!("{}: {why}", at.display());

        return Ok(Inbox::default());
      }
    };

    crate::reading::whole(&value)
  }
}

pub fn closing_one(id: u32) -> Result<Command, Never> {
  cli::effect(&[
    "--user",
    "call",
    NOTIFICATIONS,
    AT,
    NOTIFICATIONS,
    CLOSE_NOTIFICATION,
    "u",
    &id.to_string(),
  ])
}

pub fn opening_one(id: u32, raised: u64) -> Result<Command, Never> {
  cli::effect(&[
    "--user",
    "call",
    NOTIFICATIONS,
    AT,
    APPLICATION,
    OPEN_NOTIFICATION,
    "ut",
    &id.to_string(),
    &raised.to_string(),
  ])
}

pub fn clear_all() -> Result<Command, Never> {
  call(CLEAR_ALL)
}

pub fn quieten() -> Result<Command, Never> {
  call(QUIETEN)
}

pub fn quiet_on() -> Result<Command, Never> {
  call(QUIET_ON)
}

pub fn quiet_off() -> Result<Command, Never> {
  call(QUIET_OFF)
}

fn call(member: &str) -> Result<Command, Never> {
  cli::effect(&["--user", "call", NOTIFICATIONS, AT, APPLICATION, member])
}
