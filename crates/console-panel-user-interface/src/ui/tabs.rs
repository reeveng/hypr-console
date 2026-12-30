//! Tabbed windows share shortcuts across content, editors and the focused tab strip.

use crate::keys::{
  self,
  application::{Registry, register},
  bindings::{Chord, Focus, Input::Keyboard, Job, Shortcuts},
  panel,
};
use console_core_never::Never;
use console_core_schema::Schema;
use console_core_state_machine::portable::Effect;
use console_draw_surface::PhysicalKeyPress;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
  New,
  Private,
  Close,
  Next,
  Previous,
  FocusNext,
  FocusPrevious,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
  Previous,
  Next,
}

impl Direction {
  pub fn step(self) -> Result<i32, Never> {
    Ok(match self {
      Self::Previous => -1,
      Self::Next => 1,
    })
  }

  #[doc = "Cycle through tab keys in schema order, regardless of their storage order."]
  #[doc = "Skip the active tab and wrap only when no key lies ahead."]
  pub fn adjacent<S: Schema>(
    self,
    schema: &S,
    active: &S::Value,
    keys: impl IntoIterator<Item = S::Value>,
  ) -> Result<Option<S::Value>, S::Error>
  where
    S::Value: Ord,
  {
    use core::cmp::Ordering::{Equal, Greater, Less};

    schema.check(active)?;
    let mut ahead = None;
    let mut wrapped = None;

    for key in keys {
      schema.check(&key)?;
      let Ok(side) = schema.order_of_valid(&key, active);
      let slot = match (self, side) {
        (_, Equal) => continue,
        (Self::Previous, Less) | (Self::Next, Greater) => &mut ahead,
        (Self::Previous, Greater) | (Self::Next, Less) => &mut wrapped,
      };

      match slot {
        None => *slot = Some(key),
        Some(best) => {
          let Ok(order) = schema.order_of_valid(&key, best);

          match (self, order) {
            (Self::Previous, Greater) | (Self::Next, Less) => *best = key,
            (Self::Previous, Less) | (Self::Next, Greater) | (_, Equal) => {}
          }
        }
      }
    }

    Ok(ahead.or(wrapped))
  }
}

const CTRL: &[&str] = &["ctrl"];
const CTRL_SHIFT: &[&str] = &["ctrl", "shift"];

const JOBS: [(Job, &str, Command); 5] = [
  (
    Job {
      slug: "new-tab",
      defaults: &[(Keyboard, CTRL, "t")],
    },
    "New tab",
    Command::New,
  ),
  (
    Job {
      slug: "private-tab",
      defaults: &[(Keyboard, CTRL_SHIFT, "p")],
    },
    "New private tab",
    Command::Private,
  ),
  (
    Job {
      slug: "close-tab",
      defaults: &[(Keyboard, CTRL, "w")],
    },
    "Close tab",
    Command::Close,
  ),
  (
    Job {
      slug: "next-tab",
      defaults: &[(Keyboard, CTRL, "tab")],
    },
    "Next tab",
    Command::Next,
  ),
  (
    Job {
      slug: "previous-tab",
      defaults: &[(Keyboard, CTRL_SHIFT, "tab")],
    },
    "Previous tab",
    Command::Previous,
  ),
];

pub struct Controls {
  shortcuts: Shortcuts<Command>,
  panel: panel::Keys,
}

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    keys::with_registry(name, Self::configured())
  }

  #[must_use]
  pub fn configured() -> impl Effect<Self, Never, Registry> {
    |registry: &mut Registry| {
      let Ok(shortcuts) = register(JOBS).run(registry);
      let Ok(panel) = panel::configured().run(registry);
      Ok(Self { shortcuts, panel })
    }
  }

  pub fn command(&self, press: PhysicalKeyPress, focus: Focus) -> Result<Option<Command>, Never> {
    let Ok(command) = self.shortcuts.action(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      focus,
    );

    match (focus, command) {
      (Focus::Navigation, None) => self.strip(press),
      _ => Ok(command),
    }
  }

  pub(super) fn panel_command(
    &self,
    press: PhysicalKeyPress,
    focus: Focus,
  ) -> Result<panel::Command, Never> {
    self.panel.command(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      press.translated.key,
      focus,
    )
  }

  fn strip(&self, press: PhysicalKeyPress) -> Result<Option<Command>, Never> {
    use panel::Command::*;
    let Ok(input) = self.panel_command(press, Focus::Navigation);
    Ok(match input {
      NextTab => Some(Command::FocusNext),
      PreviousTab => Some(Command::FocusPrevious),
      Cancel | Back | Activate | More | Up | Down | Left | Right | PageUp | PageDown | Prefix
      | Forward | Backward | Shift | Count(_) | Other => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::bindings::Tasks;
  use console_draw_surface::{KeyPress, Keysym};
  use console_input_event_devices::KeyCode;

  fn press(code: KeyCode, held: u32) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::with_modifiers(Keysym::a, held);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: held,
      translated,
    })
  }

  #[test]
  fn cycling_follows_checked_tab_order_and_wraps_at_either_end() {
    use Direction::{Next, Previous};
    use console_core_schema::{InvalidInteger, Unsigned};

    let ids = Unsigned(1..=12);
    let unsorted = [11, 3, 8, 1, 6];
    assert_eq!(Next.adjacent(&ids, &6, unsorted), Ok(Some(8)));
    assert_eq!(Previous.adjacent(&ids, &6, unsorted), Ok(Some(3)));
    assert_eq!(Next.adjacent(&ids, &11, unsorted), Ok(Some(1)));
    assert_eq!(Previous.adjacent(&ids, &1, unsorted), Ok(Some(11)));
    assert_eq!(Next.adjacent(&ids, &5, [5]), Ok(None));
    assert_eq!(Previous.adjacent(&ids, &4, []), Ok(None));
    assert_eq!(Next.adjacent(&ids, &0, []), Err(InvalidInteger::OutOfRange));
    assert_eq!(
      Next.adjacent(&ids, &4, [5, 13]),
      Err(InvalidInteger::OutOfRange)
    );
  }

  #[test]
  fn physical_tab_commands_respect_overrides_and_text_focus()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      panel-next-tab = "keyboard: x"
      "app.tabs.panel-next-tab" = "keyboard: y"
      "app.tabs.new-tab" = "keyboard: ctrl + q"
      "app.tabs.close-tab" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("tabs", tasks);
    let Ok(keys) = Controls::configured().run(&mut registry);
    let Ok(next) = press(KeyCode::KEY_Y, 0);
    let Ok(shared) = press(KeyCode::KEY_X, 0);
    let Ok(new) = press(KeyCode::KEY_Q, KeyPress::CONTROL);
    let Ok(old) = press(KeyCode::KEY_T, KeyPress::CONTROL);
    let Ok(close) = press(KeyCode::KEY_W, KeyPress::CONTROL);
    assert_eq!(
      keys.command(next, Focus::Navigation),
      Ok(Some(Command::FocusNext))
    );
    assert_eq!(keys.command(next, Focus::Text), Ok(None));
    assert_eq!(keys.command(shared, Focus::Navigation), Ok(None));
    assert_eq!(keys.command(new, Focus::Text), Ok(Some(Command::New)));
    assert_eq!(keys.command(old, Focus::Navigation), Ok(None));
    assert_eq!(keys.command(close, Focus::Text), Ok(None));
    Ok(())
  }

  #[test]
  fn default_tab_commands_follow_physical_keys() {
    let Ok(keys) = Controls::configured().run(&mut Registry::default());
    let control = KeyPress::CONTROL;

    for (code, held, command) in [
      (KeyCode::KEY_T, control, Command::New),
      (KeyCode::KEY_P, control | 1, Command::Private),
      (KeyCode::KEY_W, control, Command::Close),
      (KeyCode::KEY_TAB, control, Command::Next),
      (KeyCode::KEY_TAB, control | 1, Command::Previous),
      (KeyCode::KEY_H, 1, Command::FocusPrevious),
      (KeyCode::KEY_L, 1, Command::FocusNext),
    ] {
      let Ok(key) = press(code, held);
      assert_eq!(keys.command(key, Focus::Navigation), Ok(Some(command)));
    }
  }
}
