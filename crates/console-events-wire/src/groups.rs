//! The event groups and payloads exchanged by the relay and its clients.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
  pub event_group: EventGroup,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventGroup {
  Compositor,
  Sound,
  Network,
  Wifi,
  Bluetooth,
  Battery,
  Notifications,
  Units,
  Player,
  Path(PathBuf),
}
