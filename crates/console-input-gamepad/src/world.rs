//! A world of input devices that exist only inside one test.
//!
//! The daemons find their devices by asking evdev what is plugged in. That is
//! the right way round on the machine and the wrong way round in a test: it
//! needs /dev/uinput, root, and a kernel that will then deliver whatever comes
//! out to whatever has focus. So the same daemons are run against this, with
//! devices built from the same capture the real emulator uses.
//!
//! What this gives that the real thing cannot is a clock. Time is a number
//! someone else holds, so a stick held for exactly one second scrolls exactly
//! as far as the arithmetic says, every run, on any machine.

use console_core_schema::{Identity, Schema};
use std::collections::BTreeMap;

use console_core_never::Never;
use console_input_event_devices::{EventType, InputEvent};

use crate::capture::Descriptor;
use crate::devices::{Has, Sink};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
  Plugged,
  Unplugged,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
  pub path: String,
  pub waiting: Vec<InputEvent>,
  connection: Connection,
}

impl Device {
  pub fn connection(&self) -> Result<Connection, Never> {
    Ok(self.connection)
  }

  fn visible_path(&self) -> Result<Option<&str>, Never> {
    Ok(match self.connection {
      Connection::Plugged => Some(&self.path),
      Connection::Unplugged => None,
    })
  }

  pub fn unplug(&mut self) -> Result<(), Never> {
    self.connection = Connection::Unplugged;
    self.waiting.clear();

    Ok(())
  }

  pub fn plug(&mut self) -> Result<(), Never> {
    self.connection = Connection::Plugged;

    Ok(())
  }

  pub fn drain(&mut self) -> Result<Vec<InputEvent>, Never> {
    Ok(std::mem::take(&mut self.waiting))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
  pub kind: EventType,
  pub code: u16,
  pub value: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct World {
  pub devices: BTreeMap<String, Device>,
  pub log: Vec<(String, Written)>,
}

impl World {
  pub fn of(descriptors: BTreeMap<String, Descriptor>) -> Result<Self, Never> {
    Ok(World {
      devices: descriptors
        .keys()
        .enumerate()
        .map(|(number, role)| {
          let device = Device {
            path: format!("/dev/input/event{number}"),
            waiting: Vec::new(),
            connection: Connection::Plugged,
          };
          (role.clone(), device)
        })
        .collect(),
      log: Vec::new(),
    })
  }

  pub fn plugged(&self) -> Result<Vec<String>, Never> {
    Ok(
      self
        .devices
        .values()
        .flat_map(|device| {
          let Ok(path) = device.visible_path();
          path.map(str::to_owned)
        })
        .collect(),
    )
  }

  pub fn role_at(&self, path: &str) -> Result<Option<&str>, Never> {
    Ok(self.devices.iter().find_map(|(role, device)| {
      let Ok(visible) = device.visible_path();
      let Ok(selected) =
        Identity::SCHEMA.when_equivalent(&visible, &Some(path), || role.as_str());
      selected
    }))
  }

  fn events_for<'a>(
    &'a self,
    role: &'a str,
  ) -> Result<impl Iterator<Item = Written> + 'a, Never> {
    Ok(self.log.iter().flat_map(move |(said, event)| {
      let Ok(selected) = Identity::SCHEMA.when_equivalent(&said.as_str(), &role, || *event);
      selected
    }))
  }

  pub fn writes_by(&self, role: &str) -> Result<Vec<Written>, Never> {
    let Ok(events) = self.events_for(role);
    Ok(events.collect())
  }

  pub fn of_kind(
    &self,
    role: &str,
    kind: EventType,
    code: Option<u16>,
  ) -> Result<Vec<Written>, Never> {
    let Ok(events) = self.events_for(role);
    Ok(
      events
        .flat_map(|event| {
          let key = (event.kind, code.map(|_| event.code));
          let Ok(selected) = Identity::SCHEMA.when_equivalent(&key, &(kind, code), || event);
          selected
        })
        .collect(),
    )
  }

  pub fn total(&self, role: &str, kind: EventType, code: u16) -> Result<i32, Never> {
    let of_kind = self.of_kind(role, kind, Some(code))?;

    Ok(of_kind.iter().map(|what| what.value).sum())
  }
}

impl Sink for World {
  fn path(&self, role: &str) -> Option<String> {
    self.devices.get(role).map(|device| device.path.clone())
  }

  fn has(&self, role: &str) -> Has {
    Has::from(self.devices.get(role))
  }

  fn write(&mut self, role: &str, kind: EventType, code: u16, value: i32) {
    match self.devices.get_mut(role) {
      Some(device) => {
        device.waiting.push(InputEvent { kind, code, value });
        self
          .log
          .push((role.to_string(), Written { kind, code, value }));
      }
      None => {}
    }
  }

  fn syn(&mut self, role: &str) {
    match self.devices.get_mut(role) {
      Some(device) => {
        device.waiting.push(InputEvent::REPORT);
      }
      None => {}
    }
  }

  fn close(&mut self) {
    for device in self.devices.values_mut() {
      let Ok(()) = device.unplug();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::GamepadError;
  use crate::capture::load_capture;

  fn world() -> Result<World, GamepadError> {
    let seen = load_capture()?;
    let Ok(world) = World::of(seen);

    Ok(world)
  }

  #[test]
  fn every_device_gets_a_path_of_its_own() -> Result<(), GamepadError> {
    let world = world()?;
    let mut paths: Vec<String> = world.devices.values().map(|d| d.path.clone()).collect();

    paths.sort();
    paths.dedup();

    assert_eq!(paths.len(), world.devices.len());

    Ok(())
  }

  #[test]
  fn what_is_written_is_waiting_and_is_remembered() -> Result<(), GamepadError> {
    let mut world = world()?;

    world.write("pad", EventType::KEY, 304, 1);
    world.syn("pad");

    assert_eq!(
      world.writes_by("pad"),
      Ok(vec![Written {
        kind: EventType::KEY,
        code: 304,
        value: 1
      }])
    );
    assert_eq!(
      world.devices.get("pad").map(|pad| pad.waiting.len()),
      Some(2),
      "the event and its report"
    );

    Ok(())
  }

  #[test]
  fn a_device_that_has_gone_is_not_there_to_be_found() -> Result<(), GamepadError> {
    let mut world = world()?;
    let path = world.path("pad").ok_or(GamepadError::NotFound("pad"))?;

    assert_eq!(world.role_at(&path), Ok(Some("pad")));

    let pad = world
      .devices
      .get_mut("pad")
      .ok_or(GamepadError::NotFound("pad"))?;
    assert_eq!(pad.connection(), Ok(Connection::Plugged));
    pad.waiting.push(InputEvent::REPORT);
    let Ok(()) = pad.unplug();
    assert_eq!(pad.connection(), Ok(Connection::Unplugged));
    assert_eq!(pad.drain(), Ok(Vec::new()));
    let Ok(plugged) = world.plugged();

    assert_eq!(world.role_at(&path), Ok(None));
    assert!(!plugged.contains(&path));

    let disconnected = world
      .devices
      .get_mut("pad")
      .ok_or(GamepadError::NotFound("pad"))?;
    let Ok(()) = disconnected.plug();
    assert_eq!(world.role_at(&path), Ok(Some("pad")));

    Ok(())
  }

  #[test]
  fn a_wheel_is_how_far_it_turned_rather_than_how_often() -> Result<(), GamepadError> {
    let mut world = world()?;

    for notch in [1, 1, -1] {
      world.write("mouse", EventType::RELATIVE, 8, notch);
    }

    let Ok(turned) = world.of_kind("mouse", EventType::RELATIVE, Some(8));

    assert_eq!(world.total("mouse", EventType::RELATIVE, 8), Ok(1));
    assert_eq!(turned.len(), 3);

    Ok(())
  }

  #[test]
  fn writing_to_a_device_that_is_not_there_writes_nothing() -> Result<(), GamepadError> {
    let mut world = world()?;

    world.write("trackball", EventType::KEY, 1, 1);

    assert!(world.log.is_empty());

    Ok(())
  }
}
