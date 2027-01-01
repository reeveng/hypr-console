//! Default workspace shortcuts and the evdev translation used by the
//! Wayland seat. The portable input layer owns chord matching and suppression.

use crate::ScriptId;
use console_compositor_core::input::{Chord, Modifier, Modifiers};
use console_compositor_core::output::OutputId;
use console_compositor_layout::workspaces::{
  self, Direction, SpecialWorkspace, Visit, WorkspaceId,
};
use console_core_geometry::Rectangle;
use console_core_never::Never;
use console_input_event_devices::keys::KeyCode;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub enum Target {
  Focused,
  Window(u64),
}

#[derive(Clone, Copy)]
pub enum Navigation {
  Focus,
  Swap,
}

#[derive(Clone)]
pub enum DesktopAction {
  FocusOutput(OutputId),
  Switch(WorkspaceId),
  Previous,
  ToggleSpecial(SpecialWorkspace),
  Move {
    target: Target,
    workspace: WorkspaceId,
    visit: Visit,
  },
  Focus(u64),
  Navigate {
    direction: workspaces::Direction,
    operation: Navigation,
  },
  Disconnect(u64),
  ToOutput {
    workspace: WorkspaceId,
    output: OutputId,
  },
  ToRoot,
  Beside {
    window: u64,
    anchor: u64,
    side: workspaces::Direction,
  },
  Resize {
    target: Target,
    x: i32,
    y: i32,
  },
  ResizeAligned(console_compositor_commands::RequestedDirection),
  Close(Target),
  ToggleFullscreen(Target),
  ToggleFloating(Target),
  TogglePinned(Target),
  Preselect(Option<workspaces::Direction>),
  PlaceFloating {
    target: Target,
    area: Rectangle<i32>,
  },
}

#[derive(Clone)]
pub enum Binding {
  Desktop(DesktopAction),
  Script(ScriptId),
  Shortcut(u32),
}

pub type Bindings = BTreeMap<Chord<u16>, Binding>;

pub fn default_bindings() -> Result<Bindings, Never> {
  let Ok(super_only) = Modifiers::held([Modifier::Super]);
  let Ok(shift_super) = Modifiers::held([Modifier::Shift, Modifier::Super]);
  let mut bindings = Bindings::new();

  let Ok(()) = add_workspace_bindings(&mut bindings, super_only, shift_super);

  for (key, action) in [
    (KeyCode::KEY_TAB, DesktopAction::Previous),
    (
      KeyCode::KEY_F,
      DesktopAction::ToggleFullscreen(Target::Focused),
    ),
    (KeyCode::KEY_C, DesktopAction::Close(Target::Focused)),
    (
      KeyCode::KEY_V,
      DesktopAction::ToggleFloating(Target::Focused),
    ),
  ] {
    let chord = Chord {
      key: key.0,
      modifiers: super_only,
    };
    let _existing = bindings.insert(chord, Binding::Desktop(action));
  }

  Ok(bindings)
}

fn add_workspace_bindings(
  bindings: &mut Bindings,
  super_only: Modifiers,
  shift_super: Modifiers,
) -> Result<(), Never> {
  for (key, number) in [
    (KeyCode::KEY_1, 1),
    (KeyCode::KEY_2, 2),
    (KeyCode::KEY_3, 3),
    (KeyCode::KEY_4, 4),
    (KeyCode::KEY_5, 5),
    (KeyCode::KEY_6, 6),
    (KeyCode::KEY_7, 7),
    (KeyCode::KEY_8, 8),
    (KeyCode::KEY_9, 9),
    (KeyCode::KEY_0, 10),
  ] {
    let workspace = {
      let Ok(optional_workspace) = WorkspaceId::numbered(number);

      match optional_workspace {
        Some(matched_workspace) => matched_workspace,
        ::core::option::Option::None => continue,
      }
    };

    let switch = Chord {
      key: key.0,
      modifiers: super_only,
    };
    let move_window = Chord {
      key: key.0,
      modifiers: shift_super,
    };
    let _existing = bindings.insert(
      switch,
      Binding::Desktop(DesktopAction::Switch(workspace.clone())),
    );
    let _existing = bindings.insert(
      move_window,
      Binding::Desktop(DesktopAction::Move {
        target: Target::Focused,
        workspace,
        visit: Visit::Switch,
      }),
    );
  }

  for (key, direction) in [
    (KeyCode::KEY_LEFT, Direction::Left),
    (KeyCode::KEY_RIGHT, Direction::Right),
    (KeyCode::KEY_UP, Direction::Up),
    (KeyCode::KEY_DOWN, Direction::Down),
  ] {
    let focus = Chord {
      key: key.0,
      modifiers: super_only,
    };
    let swap = Chord {
      key: key.0,
      modifiers: shift_super,
    };
    let _existing = bindings.insert(
      focus,
      Binding::Desktop(DesktopAction::Navigate {
        direction,
        operation: Navigation::Focus,
      }),
    );
    let _existing = bindings.insert(
      swap,
      Binding::Desktop(DesktopAction::Navigate {
        direction,
        operation: Navigation::Swap,
      }),
    );
  }

  Ok(())
}

#[must_use]
pub fn modifier_for(
  key: u16,
) -> core::result::Result<Option<Modifier>, console_core_never::Never> {
  Ok(match KeyCode(key) {
    KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => Some(Modifier::Shift),
    KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => Some(Modifier::Control),
    KeyCode::KEY_LEFTALT | KeyCode::KEY_RIGHTALT => Some(Modifier::Alt),
    KeyCode::KEY_LEFTMETA | KeyCode::KEY_RIGHTMETA => Some(Modifier::Super),
    _ => None,
  })
}
