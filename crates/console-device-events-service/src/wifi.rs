//! Wi-Fi scan completion signals from NetworkManager.

use std::{io, os::fd::OwnedFd};

use crate::serving::Publisher;

use console_bus_freedesktop::connection::{BUS, Bus, ConnectionError};
use console_bus_freedesktop::connection::{Effect, LocalBus};
use console_bus_freedesktop::messages::{Kind, Message};
use console_bus_freedesktop::properties;
use console_core_effect_hosted::LiveClock;
use console_core_never::Never;
use console_program_contract::EventGroup;

use crate::sources::{self, Worker};
use console_device_events_client::again::{SCAN_COMPLETE, Worth};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const OWNER_CHANGED: &str = "NameOwnerChanged";
const LAST_SCAN: &str = "LastScan";

fn listen(stop: &OwnedFd) -> Result<Bus, ConnectionError> {
  let mut bus = Bus::system_until(stop).run(&mut LocalBus)?;
  Bus::subscribe(&format!(
    "type='signal',sender='{BUS}',interface='{BUS}',member='{OWNER_CHANGED}',arg0='{SERVICE}'"
  ))
  .run(&mut bus)?;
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

  Ok(Worth::from(!matches!((changed, needs_read), (None, false))))
}

#[must_use = "this effect does nothing until it is run"]
pub(crate) fn hold<Dependency: console_operating_system::latch::Wakeups>(
  clock: LiveClock,
  say: Publisher,
) -> impl console_operating_system::Effect<Worker, io::Error, Dependency> {
  sources::bus(clock, EventGroup::Wifi, say, listen, event)
}

fn event(message: &Message) -> Result<Option<String>, Never> {
  match (
    message.kind,
    message.interface.as_deref(),
    message.member.as_deref(),
    message.values.as_slice(),
  ) {
    (Kind::Signal, Some(BUS), Some(OWNER_CHANGED), [name, _, _]) => {
      let Ok(owner) = name.text();
      return Ok((owner == Some(SERVICE)).then(|| sources::REFRESH.to_owned()));
    }
    _other_message => {}
  }

  let Ok(worth) = scanned(message);
  Ok(match worth {
    Worth::Ignoring => None,
    Worth::Querying => Some(SCAN_COMPLETE.to_string()),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_bus_freedesktop::messages::Value;

  #[test]
  fn a_network_manager_restart_refreshes_views_without_triggering_roaming() {
    for (old, new) in [(":1.2", ""), ("", ":1.3"), (":1.3", ":1.4")] {
      let mut message = Message {
        kind: Kind::Signal,
        interface: Some(BUS.to_owned()),
        member: Some(OWNER_CHANGED.to_owned()),
        values: vec![
          Value::Word(SERVICE.to_owned()),
          Value::Word(old.to_owned()),
          Value::Word(new.to_owned()),
        ],
        ..Message::default()
      };
      assert_eq!(event(&message), Ok(Some(sources::REFRESH.to_owned())));
      assert_eq!(crate::again::scanned(sources::REFRESH), Ok(Worth::Ignoring));
      message.values = vec![Value::Word("org.bluez".to_owned()); 3];
      assert_eq!(event(&message), Ok(None));
    }
  }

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
