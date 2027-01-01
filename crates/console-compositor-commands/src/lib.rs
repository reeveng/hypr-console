//! Versioned compositor commands shared by desktop apps and the service.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod display;
pub mod window;
pub mod workspace;

use alloc::{boxed::Box, string::String, vec::Vec};
use console_compositor_core::output::Power;
use console_compositor_core::session::Protection;
use console_compositor_layout::workspaces::{Direction, Visit};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_display_modes::AvailableMode;
use core::cmp::Ordering;
use core::fmt;
use serde::{Deserialize, Deserializer, Serialize, de};
use workspace::{AbsoluteWorkspace, ControlWorkspace, ToggleSpecialWorkspace};

pub const VERSION: u16 = 1;
pub const CONTROL_ENV: &str = "CONSOLE_COMPOSITOR_CONTROL";
pub const REQUEST_BYTES: u32 = 65_536;

#[doc = "Shared wire representation for protection queries and refused stops."]
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionSnapshot {
  Unlocked,
  Securing,
  Locked,
}

impl From<Protection> for ProtectionSnapshot {
  fn from(state: Protection) -> Self {
    match state {
      Protection::Unlocked => Self::Unlocked,
      Protection::Securing => Self::Securing,
      Protection::Locked => Self::Locked,
    }
  }
}

impl From<ProtectionSnapshot> for Protection {
  fn from(state: ProtectionSnapshot) -> Self {
    match state {
      ProtectionSnapshot::Unlocked => Self::Unlocked,
      ProtectionSnapshot::Securing => Self::Securing,
      ProtectionSnapshot::Locked => Self::Locked,
    }
  }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
  pub version: u16,
  pub request: Command,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
  PlaceLaunch {
    pid: i32,
    placement: window::Placement,
  },
  Outputs,
  OutputConfigurations,
  ConfigureOutput {
    output: u32,
    connector: String,
    settings: OutputConfiguration,
  },
  ConfigureOutputs {
    outputs: Vec<OutputRequest>,
  },
  FocusOutput {
    output: u32,
  },
  Preselect {
    side: Option<RequestedDirection>,
  },
  TogglePinned {
    id: Option<u64>,
  },
  PlaceBeside {
    id: u64,
    anchor: u64,
    side: RequestedDirection,
  },
  MoveToRoot,
  WorkspaceToOutput {
    workspace: ControlWorkspace,
    output: u32,
  },
  DisconnectWindow {
    id: u64,
  },
  ResizeWindow {
    id: Option<u64>,
    x: i32,
    y: i32,
  },
  ResizeAligned {
    direction: RequestedDirection,
  },
  SwapSplit,
  SetColorGains {
    gains: [u16; 3],
  },
  PasteInto {
    id: u64,
  },
  SetLayouts {
    layouts: Vec<String>,
  },
  SwitchLayout {
    index: u32,
  },
  RegisterShortcuts {
    shortcuts: Vec<Shortcut>,
  },
  Shell,
  Windows,
  Workspaces,
  Layers,
  SessionProtection,
  StopWhenUnlocked,
  SetDisplayPower {
    power: RequestedPower,
  },
  SwitchWorkspace {
    workspace: ControlWorkspace,
  },
  PreviousWorkspace,
  ToggleSpecialWorkspace(ToggleSpecialWorkspace),
  MoveWindowToWorkspace {
    id: Option<u64>,
    workspace: ControlWorkspace,
    #[serde(default)]
    visit: RequestedVisit,
  },
  FocusWindow {
    id: u64,
  },
  FocusDirection {
    direction: RequestedDirection,
  },
  SwapDirection {
    direction: RequestedDirection,
  },
  CloseWindow {
    id: Option<u64>,
  },
  ToggleFullscreen {
    id: Option<u64>,
  },
  ToggleFloating {
    id: Option<u64>,
  },
  SetFloatingGeometry {
    id: Option<u64>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
  },
  SetBindings {
    bindings: Vec<RequestedBinding>,
  },
  ReloadConfiguration,
  RunScript {
    name: String,
  },
  ToggleSplit,
  SetSplitRatio {
    ratio: f32,
  },
  SetWindowMode {
    id: u64,
    mode: RequestedMode,
  },
  Stop,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputRequest {
  pub output: u32,
  pub connector: String,
  pub settings: OutputConfiguration,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfiguration {
  #[serde(with = "display::Mode")]
  pub mode: AvailableMode,
  pub x: i32,
  pub y: i32,
  pub scale_percent: u16,
  pub transform: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedMode {
  Tiled,
  Fullscreen,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedPower {
  On,
  Off,
}

impl From<RequestedPower> for Power {
  fn from(requested: RequestedPower) -> Self {
    match requested {
      RequestedPower::On => Self::On,
      RequestedPower::Off => Self::Off,
    }
  }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedVisit {
  #[default]
  Stay,
  Switch,
}

impl From<RequestedVisit> for Visit {
  fn from(value: RequestedVisit) -> Self {
    match value {
      RequestedVisit::Stay => Self::Stay,
      RequestedVisit::Switch => Self::Switch,
    }
  }
}

#[derive(
  Debug, PartialEq, Eq, Hash, Clone, Copy, Deserialize, Serialize, console_core_words::Words,
)]
#[serde(rename_all = "snake_case")]
pub enum RequestedDirection {
  #[words(name = "left")]
  Left,
  #[words(name = "right")]
  Right,
  #[words(name = "up")]
  Up,
  #[words(name = "down")]
  Down,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedModifier {
  Shift,
  Control,
  Alt,
  Super,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedBinding {
  pub key: Box<str>,
  pub modifiers: Box<[RequestedModifier]>,
  pub command: BindingCommand,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingCommand {
  SwitchWorkspace {
    workspace: AbsoluteWorkspace,
  },
  PreviousWorkspace,
  ToggleSpecialWorkspace(ToggleSpecialWorkspace),
  MoveWindowToWorkspace {
    workspace: AbsoluteWorkspace,
    #[serde(default)]
    visit: RequestedVisit,
  },
  FocusDirection {
    direction: RequestedDirection,
  },
  SwapDirection {
    direction: RequestedDirection,
  },
  CloseWindow,
  ToggleFullscreen,
  ToggleFloating,
  TogglePinned,
  Preselect {
    side: Option<RequestedDirection>,
  },
  RunScript {
    name: String,
  },
}

impl From<RequestedDirection> for Direction {
  fn from(value: RequestedDirection) -> Self {
    match value {
      RequestedDirection::Left => Self::Left,
      RequestedDirection::Right => Self::Right,
      RequestedDirection::Up => Self::Up,
      RequestedDirection::Down => Self::Down,
    }
  }
}

impl RequestedDirection {
  pub const fn resize_delta(self) -> Result<(i32, i32), Never> {
    Ok(match self {
      Self::Left => (-32, 0),
      Self::Right => (32, 0),
      Self::Up => (0, -32),
      Self::Down => (0, 32),
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Shortcut {
  pub code: u16,
  pub held: u64,
  pub about: Box<str>,
  pub locked: LockBehavior,
  pub repeating: RepeatMode,
}

impl<'de> Deserialize<'de> for Shortcut {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fields {
      code: u16,
      held: u64,
      about: ShortcutDescription,
      #[serde(default)]
      locked: LockBehavior,
      #[serde(default)]
      repeating: RepeatMode,
    }

    let Fields {
      code,
      held,
      about,
      locked,
      repeating,
    } = Fields::deserialize(input)?;

    Ok(Self {
      code,
      held,
      about: about.0,
      locked,
      repeating,
    })
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(from = "bool", into = "bool")]
pub enum LockBehavior {
  EvenThen,
  #[default]
  Unlocked,
}

impl From<bool> for LockBehavior {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::EvenThen,
      false => Self::Unlocked,
    }
  }
}

impl From<LockBehavior> for bool {
  fn from(behavior: LockBehavior) -> Self {
    matches!(behavior, LockBehavior::EvenThen)
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(from = "bool", into = "bool")]
pub enum RepeatMode {
  WhileHeld,
  #[default]
  Once,
}

impl From<bool> for RepeatMode {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::WhileHeld,
      false => Self::Once,
    }
  }
}

impl From<RepeatMode> for bool {
  fn from(mode: RepeatMode) -> Self {
    matches!(mode, RepeatMode::WhileHeld)
  }
}

struct ShortcutDescription(Box<str>);

struct ReadDescription;

impl de::Visitor<'_> for ReadDescription {
  type Value = ShortcutDescription;

  fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      out,
      "a shortcut description of at most {REQUEST_BYTES} bytes"
    )
  }

  fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
    let Ok(limit) = index(REQUEST_BYTES);

    match text.len().cmp(&limit) {
      Ordering::Less | Ordering::Equal => Ok(ShortcutDescription(Box::from(text))),
      Ordering::Greater => Err(E::invalid_length(text.len(), &self)),
    }
  }
}

impl<'de> Deserialize<'de> for ShortcutDescription {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    input.deserialize_str(ReadDescription)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor_layout::workspaces::SpecialWorkspace;
  use serde_json::json;

  #[test]
  fn shortcut_modes_keep_the_existing_boolean_wire_fields() -> Result<(), serde_json::Error> {
    let request =
      json!({"code": 30, "held": 0, "about": "Open", "locked": true, "repeating": false});
    let shortcut: Shortcut = serde_json::from_value(request.clone())?;
    let returned = serde_json::to_value(&shortcut)?;
    let defaults: Shortcut =
      serde_json::from_value(json!({"code": 30, "held": 0, "about": "Open"}))?;

    assert_eq!(shortcut.locked, LockBehavior::EvenThen);
    assert_eq!(shortcut.repeating, RepeatMode::Once);
    assert_eq!(returned, request);
    assert_eq!(defaults.locked, LockBehavior::Unlocked);
    assert_eq!(defaults.repeating, RepeatMode::Once);

    Ok(())
  }

  #[test]
  fn rejects_shortcut_descriptions_larger_than_one_control_packet() {
    let oversized = "x".repeat(65_537);
    let received =
      serde_json::from_value::<Shortcut>(json!({"code": 30, "held": 0, "about": oversized}));
    let length_fault = received.map_err(|fault| fault.classify());

    assert!(matches!(
      length_fault,
      Err(serde_json::error::Category::Data)
    ));
  }

  #[test]
  fn special_workspace_keeps_its_optional_name_on_the_wire() -> Result<(), serde_json::Error> {
    let default: Command = serde_json::from_value(json!({"action": "toggle_special_workspace"}))?;
    let explicit_default = json!({"action": "toggle_special_workspace", "name": null});
    let binding_default: BindingCommand = serde_json::from_value(explicit_default.clone())?;
    let request = json!({"action": "toggle_special_workspace", "name": "tools"});
    let named: Command = serde_json::from_value(request.clone())?;
    let returned = serde_json::to_value(named)?;
    let returned_default = serde_json::to_value(binding_default)?;
    let invalid = serde_json::from_value::<BindingCommand>(
      json!({"action": "toggle_special_workspace", "name": "\n"}),
    );
    let validation = invalid.map_err(|fault| fault.classify());

    assert!(matches!(
      default,
      Command::ToggleSpecialWorkspace(ToggleSpecialWorkspace {
        name: SpecialWorkspace::Default,
      })
    ));
    assert_eq!(returned, request);
    assert_eq!(returned_default, explicit_default);
    assert!(matches!(validation, Err(serde_json::error::Category::Data)));

    Ok(())
  }
}
