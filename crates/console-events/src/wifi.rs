//! Wi-Fi scan completion signals from NetworkManager.

use std::{io, os::fd::OwnedFd};

use crate::serving::Publisher;

use console_bus::connection::{Bus, ConnectionError};
use console_bus::connection::{Effect, LocalBus};
use console_bus::messages::{Kind, Message};
use console_bus::properties;
use console_core_effect::LiveClock;
use console_core_never::Never;
use console_program_contract::EventGroup;

use crate::again::Worth;
use crate::sources::{self, Worker};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const LAST_SCAN: &str = "LastScan";
pub(crate) const SCAN_COMPLETE: &str = "scan-complete";

fn listen(stop: &OwnedFd) -> Result<Bus, ConnectionError> {
  let mut bus = Bus::system_until(stop).run(&mut LocalBus)?;
  let interface = properties::INTERFACE;
  let member = properties::CHANGED;
  Bus::subscribe(&format!(
    "type='signal',sender='{SERVICE}',interface='{interface}',member='{member}',arg0='{WIRELESS}'"
  ))
  .run(&mut bus)?;

  Ok(bus)
}

fn scanned(message: &Message) -> Result<Worth, Never> {
  let (interface, updated, invalidated) = match message.values.as_slice() {
    [interface, updated, invalidated] => (interface, updated, invalidated),
    _unexpected_fields => return Ok(Worth::Ignoring),
  };

  let Ok(name) = interface.text();

  match (
    message.kind,
    message.interface.as_deref(),
    message.member.as_deref(),
    name,
  ) {
    (Kind::Signal, Some(properties::INTERFACE), Some(properties::CHANGED), Some(WIRELESS)) => {}
    _ => return Ok(Worth::Ignoring),
  }

  let Ok(changed) = updated.keyed(LAST_SCAN);
  let Ok(invalidated_2) = invalidated.listed();
  let needs_read = invalidated_2.into_iter().flatten().any(|property| {
    let Ok(name_2) = property.text();

    name_2 == Some(LAST_SCAN)
  });

  Ok(
    match ::core::primitive::bool::then_some(changed.is_some() || needs_read, ()) {
      Some(()) => Worth::Querying,
      None => Worth::Ignoring,
    },
  )
}

#[must_use]
pub(crate) fn hold<Dependency: console_operating_system_linux::latch::Wakeups>(
  clock: LiveClock,
  say: Publisher,
) -> impl console_operating_system_linux::Effect<Worker, io::Error, Dependency> {
  sources::bus(clock, EventGroup::Wifi, say, listen, |message| {
    let Ok(worth) = scanned(message);

    Ok(match worth {
      Worth::Ignoring => None,
      Worth::Querying => Some(SCAN_COMPLETE.to_string()),
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus::messages::Value;

  struct PropertyChange<'a> {
    interface: &'a str,
    property: &'a str,
  }

  fn changed(
    PropertyChange {
      interface,
      property,
    }: PropertyChange<'_>,
  ) -> Result<Message, Never> {
    Ok(Message {
      kind: Kind::Signal,
      interface: Some(properties::INTERFACE.to_string()),
      member: Some(properties::CHANGED.to_string()),
      values: vec![
        Value::Word(interface.to_string()),
        Value::List(vec![Value::Group(vec![
          Value::Word(property.to_string()),
          Value::Signed64(42),
        ])]),
        Value::List(Vec::new()),
      ],
      ..Message::default()
    })
  }

  #[test]
  fn a_scan_notification_requires_the_wireless_interface_and_its_scan_property() {
    for (interface, property, expected) in [
      (WIRELESS, LAST_SCAN, Worth::Querying),
      (WIRELESS, "Strength", Worth::Ignoring),
      (SERVICE, LAST_SCAN, Worth::Ignoring),
    ] {
      let Ok(message) = changed(PropertyChange {
        interface,
        property,
      });
      assert_eq!(scanned(&message), Ok(expected));
    }
  }
}
