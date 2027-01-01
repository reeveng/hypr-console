//! The event groups and payloads delivered to a program.

use crate::FilePath;
use alloc::string::String;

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
  Path(FilePath),
}
