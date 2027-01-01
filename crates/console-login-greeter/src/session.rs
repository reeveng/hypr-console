//! What the ring hears when it is drawn over a session rather than before one.
//!
//! Before a login there is no compositor, so the greeter reads the pad and the
//! touchscreen off the kernel itself. Choosing a pattern in the settings and
//! answering a lock are both drawn on a surface the compositor hands over, so
//! the pad arrives as the keys every panel reads and a finger as the pointer
//! every panel hears. Both are turned into the same presses and touches the
//! greeter decides with here, once, so the two surfaces cannot come to mean
//! different things by the same key.
//!
//! A lock draws the bar over the ring as well, so a finger put down on it is a
//! tap on the bar rather than the start of a pattern: [`heard`] asks the bar
//! that was drawn last before it asks the ring.

use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i32;
use console_draw_surface::{KeyPress, KeyPressKind, PointerEvent};
use console_input_configuration::panel;
use console_input_event_devices::presses::{ButtonAction, ButtonPress, Movement, Selection};
use console_login_pattern::{Direction, Touch};
use console_application_status_bar::lock_screen::LockScreenBarEvent;
use console_application_status_bar::showing::Rendered;

use crate::greeting::GreeterEvent;
use crate::picture::in_the_room;

pub fn heard(
  event: PointerEvent,
  logical: Option<Size<u32>>,
  bar: &Rendered,
) -> Result<Option<GreeterEvent>, Never> {
  let tapped = match event {
    PointerEvent::Down { at } => {
      let Ok(across) = toward_zero_i32(at.0);
      let Ok(down) = toward_zero_i32(at.1);
      let Ok(on) = bar.on(Point { x: across, y: down });

      on
    }
    PointerEvent::Moved { .. }
    | PointerEvent::Up
    | PointerEvent::Cancelled
    | PointerEvent::Scrolled { .. }
    | PointerEvent::Pinched { .. }
    | PointerEvent::Left => None,
  };

  match tapped {
    Some(action) => Ok(Some(GreeterEvent::Bar(LockScreenBarEvent::Tapped(action)))),
    None => {
      let Ok(touched) = touch(event, logical);

      Ok(touched.map(GreeterEvent::Touched))
    }
  }
}

pub fn touch(event: PointerEvent, logical: Option<Size<u32>>) -> Result<Option<Touch>, Never> {
  let room = |at: (f64, f64)| {
    logical.map(|canvas| {
      let Ok(room) = in_the_room(canvas, Point { x: at.0, y: at.1 });

      room
    })
  };

  Ok(match event {
    PointerEvent::Down { at } => room(at).map(Touch::Down),
    PointerEvent::Moved { at } => room(at).map(Touch::Moved),
    PointerEvent::Up => Some(Touch::Up),
    PointerEvent::Cancelled => Some(Touch::Cancelled),
    PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. } | PointerEvent::Left => None,
  })
}

pub fn press(key: KeyPress) -> Result<Option<ButtonPress>, Never> {
  let Ok(command) = panel::symbol(key.key);

  match (command, key.kind) {
    (panel::Command::Activate, KeyPressKind::Initial) => Ok(Some(ButtonPress::Choose)),
    (panel::Command::Cancel | panel::Command::Back, KeyPressKind::Initial) => {
      Ok(Some(ButtonPress::Back))
    }
    (other, _) => arrow(other),
  }
}

fn arrow(command: panel::Command) -> Result<Option<ButtonPress>, Never> {
  use panel::Command::*;
  Ok(match command {
    Up => Some(ButtonPress::Up),
    Down => Some(ButtonPress::Down),
    Left => Some(ButtonPress::Left),
    Right => Some(ButtonPress::Right),
    Cancel | Back | Activate | More | PageUp | PageDown | PreviousTab | NextTab | Prefix
    | Forward | Backward | Shift | Count(_) | Other => None,
  })
}

#[derive(Debug, PartialEq, Eq)]
pub enum PatternAction {
  Move(Direction),
  Choose,
  Back,
}

impl From<ButtonPress> for PatternAction {
  fn from(press: ButtonPress) -> Self {
    match ButtonAction::from(press) {
      ButtonAction::Movement(motion) => {
        let Ok(next) = direction(motion);
        Self::Move(next)
      }
      ButtonAction::Selection(Selection::Choose) => Self::Choose,
      ButtonAction::Selection(Selection::Back) => Self::Back,
    }
  }
}

fn direction(motion: Movement) -> Result<Direction, Never> {
  Ok(match motion {
    Movement::Up => Direction::Up,
    Movement::Down => Direction::Down,
    Movement::Left => Direction::Left,
    Movement::Right => Direction::Right,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_draw_surface::Keysym;

  #[test]
  fn held_buttons_only_move_the_cursor() {
    for (symbol, expected) in [
      (Keysym::Right, Some(ButtonPress::Right)),
      (Keysym::Return, None),
      (Keysym::space, None),
      (Keysym::BackSpace, None),
      (Keysym::Escape, None),
    ] {
      let Ok(mut key) = KeyPress::unmodified(symbol);
      key.kind = KeyPressKind::Repeated;
      assert_eq!(press(key), Ok(expected));
    }
  }

  #[test]
  fn text_and_panel_shortcuts_do_not_enter_a_pattern() {
    for symbol in [
      Keysym::h,
      Keysym::j,
      Keysym::k,
      Keysym::l,
      Keysym::Tab,
      Keysym::Page_Down,
      Keysym::F18,
    ] {
      let Ok(key) = KeyPress::unmodified(symbol);
      assert_eq!(press(key), Ok(None));
    }
  }

  #[test]
  fn pattern_keys_keep_movement_separate_from_selection() {
    for (symbol, action) in [
      (Keysym::Up, PatternAction::Move(Direction::Up)),
      (Keysym::Down, PatternAction::Move(Direction::Down)),
      (Keysym::Left, PatternAction::Move(Direction::Left)),
      (Keysym::Right, PatternAction::Move(Direction::Right)),
      (Keysym::space, PatternAction::Choose),
      (Keysym::KP_Enter, PatternAction::Choose),
      (Keysym::BackSpace, PatternAction::Back),
      (Keysym::Escape, PatternAction::Back),
    ] {
      let Ok(key) = KeyPress::unmodified(symbol);
      let Ok(button) = press(key);
      assert_eq!(button.map(PatternAction::from), Some(action));
    }
  }
}
