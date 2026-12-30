//! Shared panel commands. Navigation uses physical keys. The translated symbol
//! remains available for text, controller aliases and synthetic key presses.

use crate::application::{Registry, register};
use crate::bindings::{Chord, Focus, Input::Keyboard, Job, Shortcuts};
use console_core_never::Never;
use console_core_state_machine::portable::{Effect, run_shared};
use console_input_event_devices::KeyCode;
use console_input_key_symbols::{KeyPress, KeyPressKind, Keysym};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
  Cancel,
  Back,
  Activate,
  More,
  Up,
  Down,
  Left,
  Right,
  PageUp,
  PageDown,
  PreviousTab,
  NextTab,
  Prefix,
  Forward,
  Backward,
  Shift,
  Count(u32),
  Other,
}

use Command::*;

const SHIFT: &[&str] = &["shift"];
const PLAIN: &[&str] = &[];

pub const PREVIOUS_TAB: Job = Job {
  slug: "panel-previous-tab",
  defaults: &[(Keyboard, SHIFT, "h")],
};
pub const NEXT_TAB: Job = Job {
  slug: "panel-next-tab",
  defaults: &[(Keyboard, SHIFT, "l")],
};

const NAVIGATION: [(Job, &str, Command); 15] = [
  (
    Job {
      slug: "panel-cancel",
      defaults: &[(Keyboard, PLAIN, "escape")],
    },
    "Cancel",
    Cancel,
  ),
  (
    Job {
      slug: "panel-back",
      defaults: &[(Keyboard, PLAIN, "backspace")],
    },
    "Go back",
    Back,
  ),
  (
    Job {
      slug: "panel-activate",
      defaults: &[(Keyboard, PLAIN, "enter"), (Keyboard, PLAIN, "space")],
    },
    "Activate selection",
    Activate,
  ),
  (
    Job {
      slug: "panel-up",
      defaults: &[(Keyboard, PLAIN, "up"), (Keyboard, PLAIN, "k")],
    },
    "Previous row",
    Up,
  ),
  (
    Job {
      slug: "panel-down",
      defaults: &[(Keyboard, PLAIN, "down"), (Keyboard, PLAIN, "j")],
    },
    "Next row",
    Down,
  ),
  (
    Job {
      slug: "panel-left",
      defaults: &[(Keyboard, PLAIN, "left"), (Keyboard, PLAIN, "h")],
    },
    "Adjust left",
    Left,
  ),
  (
    Job {
      slug: "panel-right",
      defaults: &[(Keyboard, PLAIN, "right"), (Keyboard, PLAIN, "l")],
    },
    "Adjust right",
    Right,
  ),
  (
    Job {
      slug: "panel-page-up",
      defaults: &[(Keyboard, PLAIN, "pageup")],
    },
    "Previous page",
    PageUp,
  ),
  (
    Job {
      slug: "panel-page-down",
      defaults: &[(Keyboard, PLAIN, "pagedown")],
    },
    "Next page",
    PageDown,
  ),
  (PREVIOUS_TAB, "Previous tab", PreviousTab),
  (NEXT_TAB, "Next tab", NextTab),
  (
    Job {
      slug: "panel-tab-prefix",
      defaults: &[(Keyboard, PLAIN, "g")],
    },
    "Begin a tab command",
    Prefix,
  ),
  (
    Job {
      slug: "panel-tab-forward",
      defaults: &[(Keyboard, PLAIN, "t")],
    },
    "After tab prefix, next or numbered tab",
    Forward,
  ),
  (
    Job {
      slug: "panel-tab-backward",
      defaults: &[(Keyboard, SHIFT, "t")],
    },
    "After tab prefix, previous tab",
    Backward,
  ),
  (
    Job {
      slug: "panel-more",
      defaults: &[],
    },
    "More actions",
    More,
  ),
];

pub struct Keys(Option<Configured>);

struct Configured {
  shortcuts: Shortcuts<Command>,
  replaced: Vec<(Command, Command)>,
}

pub const DEFAULTS: Keys = Keys(None);

fn built_in(press: Chord, focus: Focus) -> Result<Option<Command>, Never> {
  const SHORTCUTS: &[((u32, KeyCode), Command)] = &[
    ((0, KeyCode::KEY_ESC), Cancel),
    ((0, KeyCode::KEY_BACKSPACE), Back),
    ((0, KeyCode::KEY_ENTER), Activate),
    ((0, KeyCode::KEY_SPACE), Activate),
    ((0, KeyCode::KEY_UP), Up),
    ((0, KeyCode::KEY_K), Up),
    ((0, KeyCode::KEY_DOWN), Down),
    ((0, KeyCode::KEY_J), Down),
    ((0, KeyCode::KEY_LEFT), Left),
    ((0, KeyCode::KEY_H), Left),
    ((0, KeyCode::KEY_RIGHT), Right),
    ((0, KeyCode::KEY_L), Right),
    ((0, KeyCode::KEY_PAGEUP), PageUp),
    ((0, KeyCode::KEY_PAGEDOWN), PageDown),
    ((1, KeyCode::KEY_H), PreviousTab),
    ((1, KeyCode::KEY_L), NextTab),
    ((0, KeyCode::KEY_G), Prefix),
    ((0, KeyCode::KEY_T), Forward),
    ((1, KeyCode::KEY_T), Backward),
  ];
  let physical = match (focus, u16::try_from(press.code)) {
    (Focus::Navigation, Ok(value)) => KeyCode(value),
    (Focus::Text, _) => return Ok(None),
    (Focus::Navigation, Err(_outside_key_range)) => return Ok(None),
  };

  run_shared(crate::lookup((press.depressed, physical)), SHORTCUTS)
}

#[must_use]
pub fn configured() -> impl Effect<Keys, Never, Registry> {
  |registry: &mut Registry| {
    let mut replaced = Vec::new();

    for (job, _, action) in NAVIGATION {
      let Ok(saved) = registry.overrides(job.slug);

      replaced.extend(saved.map(|_| (action, Other)));
    }

    let Ok(shortcuts) = register(NAVIGATION).run(registry);
    Ok(Keys(Some(Configured {
      shortcuts,
      replaced,
    })))
  }
}

impl Keys {
  pub fn command(&self, press: Chord, key: Keysym, focus: Focus) -> Result<Command, Never> {
    let Ok(matched) = match &self.0 {
      Some(custom) => custom.shortcuts.action(press, focus),
      None => built_in(press, focus),
    };

    match matched {
      Some(action) => Ok(action),
      None => self.fallback(press, key, focus),
    }
  }

  fn fallback(&self, press: Chord, key: Keysym, focus: Focus) -> Result<Command, Never> {
    let Ok(symbol) = symbol(key);
    let replaced = self
      .0
      .as_ref()
      .map_or([].as_slice(), |custom| custom.replaced.as_slice());
    let Ok(replacement) = run_shared(crate::lookup(symbol), replaced);

    match (replacement, focus, u16::try_from(press.code)) {
      (Some(command), _, _) => Ok(command),
      (None, Focus::Navigation, Ok(value)) => {
        physical_fallback(press.depressed, KeyCode(value), symbol)
      }
      (None, Focus::Text, _) => Ok(symbol),
      (None, Focus::Navigation, Err(_outside_key_range)) => Ok(symbol),
    }
  }
}

fn physical_fallback(
  depressed: u32,
  physical: KeyCode,
  symbol: Command,
) -> Result<Command, Never> {
  const DIGITS: &[(KeyCode, Command)] = &[
    (KeyCode::KEY_0, Count(0)),
    (KeyCode::KEY_1, Count(1)),
    (KeyCode::KEY_2, Count(2)),
    (KeyCode::KEY_3, Count(3)),
    (KeyCode::KEY_4, Count(4)),
    (KeyCode::KEY_5, Count(5)),
    (KeyCode::KEY_6, Count(6)),
    (KeyCode::KEY_7, Count(7)),
    (KeyCode::KEY_8, Count(8)),
    (KeyCode::KEY_9, Count(9)),
  ];

  Ok(match (depressed, physical) {
    (_, KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT) => Shift,
    (0, key) => {
      let Ok(digit) = run_shared(crate::lookup(key), DIGITS);

      match digit {
        Some(count) => count,
        None => symbol,
      }
    }
    _ => symbol,
  })
}

pub fn menu(key: Keysym) -> Result<Command, Never> {
  match key {
    Keysym::k => Ok(Up),
    Keysym::j => Ok(Down),
    _ => symbol(key),
  }
}

pub fn symbol(key: Keysym) -> Result<Command, Never> {
  const SYMBOLS: &[(Keysym, Command)] = &[
    (Keysym::Escape, Cancel),
    (Keysym::BackSpace, Back),
    (Keysym::Return, Activate),
    (Keysym::KP_Enter, Activate),
    (Keysym::space, Activate),
    (Keysym::F18, More),
    (Keysym::XF86Launch9, More),
    (Keysym::Up, Up),
    (Keysym::Down, Down),
    (Keysym::Left, Left),
    (Keysym::Right, Right),
    (Keysym::Page_Up, PageUp),
    (Keysym::Page_Down, PageDown),
  ];
  let Ok(command) = run_shared(crate::lookup(key), SYMBOLS);
  Ok(match command {
    Some(action) => action,
    None => Other,
  })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
  Copy,
  Cut,
  Paste,
  Undo,
  Redo,
  SelectAll,
  Menu,
  Other,
}

pub fn edit(press: KeyPress) -> Result<Edit, Never> {
  const CTRL: u32 = KeyPress::CONTROL;
  const CTRL_SHIFT: u32 = CTRL | 1;
  const MASK: u32 = CTRL_SHIFT | (1 << 3) | (1 << 6);
  Ok(match (press.modifiers & MASK, press.key) {
    (CTRL, Keysym::z | Keysym::Z) => Edit::Undo,
    (CTRL, Keysym::y | Keysym::Y) | (CTRL_SHIFT, Keysym::z | Keysym::Z) => Edit::Redo,
    (0, Keysym::Menu) | (1, Keysym::F10) => Edit::Menu,
    (CTRL, key) => return selection_edit(key),
    _ => Edit::Other,
  })
}

fn selection_edit(key: Keysym) -> Result<Edit, Never> {
  Ok(match key {
    Keysym::c | Keysym::C => Edit::Copy,
    Keysym::x | Keysym::X => Edit::Cut,
    Keysym::v | Keysym::V => Edit::Paste,
    Keysym::a | Keysym::A => Edit::SelectAll,
    _ => Edit::Other,
  })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Search {
  Start,
  Find,
  Clear,
  Next,
  Previous,
  Other,
}

pub fn search(press: KeyPress) -> Result<Search, Never> {
  const MASK: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);
  Ok(match (press.modifiers & MASK, press.key, press.kind) {
    (0, Keysym::slash, KeyPressKind::Initial) => Search::Start,
    (KeyPress::CONTROL, Keysym::k | Keysym::f, _) => Search::Find,
    (KeyPress::CONTROL, Keysym::u, _) => Search::Clear,
    (0, _, _) => return tab_search(press),
    _ => Search::Other,
  })
}

fn tab_search(press: KeyPress) -> Result<Search, Never> {
  Ok(match (press.key, press.modifiers & 1) {
    (Keysym::ISO_Left_Tab, _) | (Keysym::Tab, 1) => Search::Previous,
    (Keysym::Tab, _) => Search::Next,
    _ => Search::Other,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::bindings::Tasks;

  #[test]
  fn physical_counts_require_an_unmodified_navigation_key() {
    let press = Chord {
      code: u32::from(KeyCode::KEY_7.0),
      depressed: 0,
    };
    let shifted = Chord {
      depressed: 1,
      ..press
    };

    assert_eq!(
      DEFAULTS.command(press, Keysym::M, Focus::Navigation),
      Ok(Count(7))
    );
    assert_eq!(
      DEFAULTS.command(shifted, Keysym::M, Focus::Navigation),
      Ok(Other)
    );
    assert_eq!(DEFAULTS.command(press, Keysym::M, Focus::Text), Ok(Other));
    assert_eq!(DEFAULTS.command(press, Keysym::Up, Focus::Text), Ok(Up));
  }

  #[test]
  fn editing_and_search_keep_their_own_modifier_rules() {
    for (key, modifiers, expected) in [
      (Keysym::C, KeyPress::CONTROL, Edit::Copy),
      (Keysym::z, KeyPress::CONTROL, Edit::Undo),
      (Keysym::Z, KeyPress::CONTROL | 1, Edit::Redo),
      (Keysym::c, KeyPress::CONTROL | 1, Edit::Other),
      (Keysym::F10, 1, Edit::Menu),
    ] {
      let Ok(press) = KeyPress::with_modifiers(key, modifiers);
      assert_eq!(edit(press), Ok(expected));
    }

    for (key, modifiers, expected) in [
      (Keysym::Tab, 0, Search::Next),
      (Keysym::Tab, 1, Search::Previous),
      (Keysym::ISO_Left_Tab, 0, Search::Previous),
      (Keysym::Tab, KeyPress::CONTROL, Search::Other),
    ] {
      let Ok(press) = KeyPress::with_modifiers(key, modifiers);
      assert_eq!(search(press), Ok(expected));
    }
  }

  #[test]
  fn built_in_navigation_matches_registration_without_overrides() {
    let Ok(keys) = configured().run(&mut Registry::default());

    for code in 0..=255 {
      for depressed in [0, 1, 4, 8, 64] {
        let chord = Chord { code, depressed };

        for focus in [Focus::Navigation, Focus::Text] {
          assert_eq!(
            DEFAULTS.command(chord, Keysym::M, focus),
            keys.command(chord, Keysym::M, focus),
            "{chord:?}"
          );
        }
      }
    }
  }

  #[test]
  fn personalized_navigation_leaves_typing_alone_and_removes_displaced_defaults()
  -> Result<(), console_input_bindings::Unbound> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.settings.panel-down" = "keyboard: shift + h"
      "app.settings.panel-up" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("settings", tasks);
    let Ok(keys) = configured().run(&mut registry);
    let h = Chord {
      code: u32::from(KeyCode::KEY_H.0),
      depressed: 1,
    };
    assert_eq!(keys.command(h, Keysym::M, Focus::Navigation), Ok(Down));
    assert_eq!(keys.command(h, Keysym::M, Focus::Text), Ok(Other));

    for (key, symbol) in [
      (KeyCode::KEY_UP, Keysym::Up),
      (KeyCode::KEY_DOWN, Keysym::Down),
      (KeyCode::KEY_J, Keysym::j),
    ] {
      assert_eq!(
        keys.command(
          Chord {
            code: u32::from(key.0),
            depressed: 0
          },
          symbol,
          Focus::Navigation
        ),
        Ok(Other)
      );
    }

    let Ok(guide) = registry.manifest();
    assert!(guide.contains("shift + h\tNext row\n"));
    assert!(!guide.contains("Previous tab"));
    Ok(())
  }
}
