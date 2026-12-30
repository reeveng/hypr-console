//! The event groups and payloads exchanged by the relay and its clients.

use alloc::string::String;
#[cfg(feature = "std")]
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
  #[doc = "A refresh marker for one key. Values stay in the local defaults store."]
  Default(String),
  KeyboardShortcuts,
  #[cfg(feature = "std")]
  Path(PathBuf),
}
