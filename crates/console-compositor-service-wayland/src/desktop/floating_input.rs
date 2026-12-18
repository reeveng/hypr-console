//! Translate compositor mouse shortcuts and interpret floating gestures.

use super::*;
use console_compositor_core::input::{Modifier, Modifiers};
use console_input_event_devices::keys::KeyCode;

impl Desktop {
  pub(super) fn begin_floating_drag(&mut self, button: u16) -> Result<floating::Effect, Never> {
    match (self.keyboard, &self.floating_drag) {
      (Presence::Present, Drag::Idle) => {}
      (Presence::Absent, _) | (_, Drag::Active(_)) => return Ok(floating::Effect::None),
    }

    let gesture = match KeyCode(button) {
      KeyCode::BTN_LEFT => floating::Gesture::Move,
      KeyCode::BTN_RIGHT => floating::Gesture::Resize,
      _ => return Ok(floating::Effect::None),
    };

    let seat = match self.seat.as_ref() {
      Some(seat) => seat,
      None => return Ok(floating::Effect::None),
    };

    let Ok(pointer_grab) = seat.pointer_grab();

    match Presence::from(pointer_grab.is_some()) {
      Presence::Present => return Ok(floating::Effect::None),
      Presence::Absent => {}
    }

    let Ok(modifiers) = seat.shortcut_modifiers();
    let Ok(super_only) = Modifiers::held([Modifier::Super]);

    match modifiers.cmp(&super_only) {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Greater | core::cmp::Ordering::Less => {
        return Ok(floating::Effect::None);
      }
    }

    let Ok(root) = seat.pointer_root();

    let window = match self
      .windows
      .iter()
      .find(|window| root == Some(&window.surface))
    {
      Some(window) => window,
      None => return Ok(floating::Effect::None),
    };

    let Ok(placement) = self.workspaces.floating(window.managed.id);

    match (window.managed.desired.mode, placement) {
      (WindowMode::Tiled, Some(_)) => {}
      (WindowMode::Fullscreen, _) | (WindowMode::Tiled, None) => {
        return Ok(floating::Effect::None);
      }
    }

    let Ok(display) = self.window_display(window.managed.id);
    let Ok(bounds) = display.area();
    let Ok(at) = seat.position();
    let grab = floating::Grab {
      window: window.managed.id,
      button,
      at,
      area: window.managed.desired.area,
      bounds,
      gesture,
    };
    let _focused = self.workspace_request(workspaces::Request::Focus {
      window: grab.window,
      visit: Visit::Stay,
    });

    self.floating_drag.handle(floating::Request::Begin(grab))
  }
}
