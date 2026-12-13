//! Binding descriptions shared by the configuration file and the control socket.

use crate::configuration::Scripts;
use crate::desktop::{Binding, Bindings, DesktopAction, Navigation, Target, modifier_for};
use crate::workspace_spec::{AbsoluteWorkspace, RequestedSpecial};
use console_compositor_core::input::{Chord, Modifier, Modifiers};
use console_compositor_layout::workspaces::{Direction, SpecialWorkspace, Visit};
use console_input_event_devices::keys::KeyCode;
use serde::Deserialize;
use std::fmt;

#[derive(Clone, Copy, Default, Deserialize)]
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

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedDirection {
  Left,
  Right,
  Up,
  Down,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestedModifier {
  Shift,
  Control,
  Alt,
  Super,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedBinding {
  key: Box<str>,
  modifiers: Box<[RequestedModifier]>,
  command: BindingCommand,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum BindingCommand {
  SwitchWorkspace {
    workspace: AbsoluteWorkspace,
  },
  PreviousWorkspace,
  ToggleSpecialWorkspace {
    #[serde(default)]
    name: RequestedSpecial,
  },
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
  RunScript {
    name: String,
  },
}

impl BindingCommand {
  fn compile(self, scripts: &Scripts) -> Result<Binding, InvalidBinding> {
    let action = match self {
      Self::SwitchWorkspace {
        workspace: AbsoluteWorkspace(workspace),
      } => DesktopAction::Switch(workspace),
      Self::PreviousWorkspace => DesktopAction::Previous,
      Self::ToggleSpecialWorkspace { name } => {
        DesktopAction::ToggleSpecial(SpecialWorkspace::from(name))
      }
      Self::MoveWindowToWorkspace {
        workspace: AbsoluteWorkspace(workspace),
        visit,
      } => DesktopAction::Move {
        target: Target::Focused,
        workspace,
        visit: Visit::from(visit),
      },
      Self::FocusDirection { direction } => DesktopAction::Navigate {
        direction: Direction::from(direction),
        operation: Navigation::Focus,
      },
      Self::SwapDirection { direction } => DesktopAction::Navigate {
        direction: Direction::from(direction),
        operation: Navigation::Swap,
      },
      Self::CloseWindow => DesktopAction::Close(Target::Focused),
      Self::ToggleFullscreen => DesktopAction::ToggleFullscreen(Target::Focused),
      Self::ToggleFloating => DesktopAction::ToggleFloating(Target::Focused),
      Self::RunScript { name } => {
        let Ok(found) = scripts.named(&name);
        let id = found.ok_or(InvalidBinding::UnknownScript(name))?;

        return Ok(Binding::Script(id));
      }
    };

    Ok(Binding::Desktop(action))
  }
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

#[derive(Debug)]
pub enum InvalidBinding {
  UnknownKey(Box<str>),
  ModifierKey(Box<str>),
  DuplicateChord(Box<str>),
  UnknownScript(String),
}

impl fmt::Display for InvalidBinding {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownKey(key) => write!(out, "unknown binding key {key:?}"),
      Self::ModifierKey(key) => write!(out, "binding key {key:?} is a modifier"),
      Self::DuplicateChord(key) => write!(out, "duplicate chord for binding key {key:?}"),
      Self::UnknownScript(name) => write!(out, "unknown binding script {name:?}"),
    }
  }
}

impl std::error::Error for InvalidBinding {}

pub fn parsed_bindings(
  requested: Vec<RequestedBinding>,
  scripts: &Scripts,
) -> Result<Bindings, InvalidBinding> {
  let mut bindings = Bindings::new();

  for request in requested {
    let key = request
      .key
      .parse::<KeyCode>()
      .map_err(|_| InvalidBinding::UnknownKey(request.key.clone()))?;
    let Ok(modifier_key) = modifier_for(key.0);
    modifier_key.map_or(Ok(()), |_modifier| {
      Err(InvalidBinding::ModifierKey(request.key.clone()))
    })?;
    let Ok(modifiers) =
      Modifiers::held(
        request
          .modifiers
          .into_iter()
          .map(|modifier| match modifier {
            RequestedModifier::Shift => Modifier::Shift,
            RequestedModifier::Control => Modifier::Control,
            RequestedModifier::Alt => Modifier::Alt,
            RequestedModifier::Super => Modifier::Super,
          }),
      );
    let chord = Chord {
      key: key.0,
      modifiers,
    };
    let action = request.command.compile(scripts)?;

    bindings.insert(chord, action).map_or(Ok(()), |_previous| {
      Err(InvalidBinding::DuplicateChord(request.key))
    })?;
  }

  Ok(bindings)
}
