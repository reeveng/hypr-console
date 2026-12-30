//! Reading surfaces keep type-to-search and annotation text separate from navigation.

use crate::keys::{
  self,
  bindings::{Chord, Focus},
  panel,
};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_draw_surface::{KeyPress, KeyPressKind, Keysym, PhysicalKeyPress};

#[derive(Default)]
pub struct Controls {
  shortcuts: Option<panel::Keys>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Search {
  Empty,
  Filtered,
  Editing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
  Left,
  Right,
  Up,
  Down,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LibraryKey {
  Open,
  Exit,
  Search,
  Leave,
  Move(Motion),
  Edit(KeyPress),
}

#[derive(Debug, PartialEq, Eq)]
pub enum PageKey {
  Tools,
  Back,
  Previous,
  Next,
  Up,
  Down,
  Activate,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Writing {
  Character(char),
  Delete,
  DeleteWord,
  Newline,
  Finish,
}

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    let Ok(keys) = keys::for_application(name);
    Ok(Self {
      shortcuts: Some(keys),
    })
  }

  fn resolve(&self, press: PhysicalKeyPress, focus: Focus) -> Result<panel::Command, Never> {
    let keys = match self.shortcuts.as_ref() {
      Some(keys) => keys,
      None => &panel::DEFAULTS,
    };
    keys.command(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      press.translated.key,
      focus,
    )
  }

  pub fn library(
    &self,
    press: PhysicalKeyPress,
    search: Search,
  ) -> Result<Option<LibraryKey>, Never> {
    let typed = press.translated;
    let Ok(shortcut) = panel::search(typed);

    match (search, shortcut) {
      (Search::Empty | Search::Filtered, panel::Search::Start | panel::Search::Find) => {
        return Ok(Some(LibraryKey::Search));
      }
      _ => {}
    }

    let Ok(letter) = typed.key.char();

    let focus = match (search, letter.reject(|value| value.is_control())) {
      (Search::Editing, _) | (_, Some(_)) => Focus::Text,
      (_, None) => Focus::Navigation,
    };
    let Ok(command) = self.resolve(press, focus);
    library_command(command, typed, search)
  }

  pub fn writing(&self, press: PhysicalKeyPress) -> Result<Option<Writing>, Never> {
    let Ok(command) = self.resolve(press, Focus::Text);
    writing(command, press.translated)
  }

  pub fn page(&self, press: PhysicalKeyPress) -> Result<Option<PageKey>, Never> {
    let Ok(command) = self.resolve(press, Focus::Navigation);
    let key = press.translated;

    match (command, key.key, key.kind) {
      (panel::Command::More, _, _) | (panel::Command::Other, Keysym::Tab, _) => {
        Ok(Some(PageKey::Tools))
      }
      (panel::Command::Cancel | panel::Command::Back, _, kind) => {
        Ok((kind == KeyPressKind::Initial).then_some(PageKey::Back))
      }
      (panel::Command::Activate, Keysym::space, _) => Ok(Some(PageKey::Next)),
      (panel::Command::Activate, _, _) => Ok(Some(PageKey::Activate)),
      _ => page_motion(command),
    }
  }
}

fn page_motion(command: panel::Command) -> Result<Option<PageKey>, Never> {
  use panel::Command::*;

  match command {
    Left | PageUp => Ok(Some(PageKey::Previous)),
    Right | PageDown => Ok(Some(PageKey::Next)),
    Up => Ok(Some(PageKey::Up)),
    Down => Ok(Some(PageKey::Down)),
    Activate | Cancel | Back | More | PreviousTab | NextTab | Prefix | Forward | Backward
    | Shift | Count(_) | Other => Ok(None),
  }
}

fn library_command(
  command: panel::Command,
  key: KeyPress,
  search: Search,
) -> Result<Option<LibraryKey>, Never> {
  use panel::Command::*;

  match (command, search, key.key) {
    (Cancel, _, _) => Ok(
      matches!((search, key.kind), (Search::Editing, KeyPressKind::Initial))
        .then_some(LibraryKey::Leave),
    ),
    (Back, Search::Empty, _) => Ok(
      matches!(
        (key.kind, key.modifiers & KeyPress::CONTROL),
        (KeyPressKind::Initial, 0)
      )
      .then_some(LibraryKey::Exit),
    ),
    (Left | Right, Search::Editing, _) | (Activate, _, Keysym::space) => edit(key),
    (Activate, _, _) => Ok(Some(LibraryKey::Open)),
    _ => browse(command, key),
  }
}

fn browse(command: panel::Command, key: KeyPress) -> Result<Option<LibraryKey>, Never> {
  use panel::Command::*;
  let motion = match command {
    Left => Motion::Left,
    Right => Motion::Right,
    Up => Motion::Up,
    Down => Motion::Down,
    Activate | More | Cancel | Back | PageUp | PageDown | PreviousTab | NextTab | Prefix
    | Forward | Backward | Shift | Count(_) | Other => return edit(key),
  };
  Ok(Some(LibraryKey::Move(motion)))
}

fn edit(key: KeyPress) -> Result<Option<LibraryKey>, Never> {
  const COMMANDS: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);
  Ok(match (key.modifiers & COMMANDS, key.key) {
    (0, _) | (KeyPress::CONTROL, Keysym::BackSpace) => Some(LibraryKey::Edit(key)),
    _ => None,
  })
}

fn writing(command: panel::Command, key: KeyPress) -> Result<Option<Writing>, Never> {
  match (command, key.key) {
    (panel::Command::Cancel, _) => {
      Ok((key.kind == KeyPressKind::Initial).then_some(Writing::Finish))
    }
    (panel::Command::Activate, Keysym::space) => Ok(Some(Writing::Character(' '))),
    (panel::Command::Activate, _) => Ok(Some(Writing::Newline)),
    (panel::Command::Back, _) => deletion(key),
    _ => {
      let Ok(letter) = key.key.char();
      Ok(
        letter
          .reject(|value| value.is_control())
          .map(Writing::Character),
      )
    }
  }
}

fn deletion(key: KeyPress) -> Result<Option<Writing>, Never> {
  Ok(Some(match key.modifiers & KeyPress::CONTROL {
    0 => Writing::Delete,
    _ => Writing::DeleteWord,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::{application::Registry, bindings::Tasks};
  use console_core_state_machine::portable::Effect;
  use console_input_event_devices::KeyCode;

  fn press(code: KeyCode, key: Keysym) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::unmodified(key);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: 0,
      translated,
    })
  }

  #[test]
  fn remapped_page_motion_leaves_search_and_annotation_text_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.reader.panel-page-down" = "keyboard: q"
      "app.reader.panel-cancel" = "keyboard: ctrl+q"
    "#,
    )?;
    let Ok(mut registry) = Registry::new("reader", tasks);
    let Ok(shortcuts) = panel::configured().run(&mut registry);
    let controls = Controls {
      shortcuts: Some(shortcuts),
    };
    let Ok(key) = press(KeyCode::KEY_Q, Keysym::a);
    let Ok(original) = press(KeyCode::KEY_PAGEDOWN, Keysym::Page_Down);
    assert_eq!(controls.page(key), Ok(Some(PageKey::Next)));
    assert_eq!(controls.page(original), Ok(None));
    assert_eq!(
      controls.library(key, Search::Editing),
      Ok(Some(LibraryKey::Edit(key.translated)))
    );
    assert_eq!(controls.writing(key), Ok(Some(Writing::Character('a'))));
    let Ok(escape) = press(KeyCode::KEY_ESC, Keysym::Escape);
    assert_eq!(controls.writing(escape), Ok(None));
    let mut cancel = key;
    cancel.depressed_modifiers = KeyPress::CONTROL;
    assert_eq!(controls.writing(cancel), Ok(Some(Writing::Finish)));
    cancel.translated.kind = KeyPressKind::Repeated;
    assert_eq!(controls.writing(cancel), Ok(None));
    Ok(())
  }

  #[test]
  fn space_is_text_in_search_and_turns_a_page_while_reading() {
    let controls = Controls::default();
    let Ok(space) = press(KeyCode::KEY_SPACE, Keysym::space);
    assert_eq!(
      controls.library(space, Search::Empty),
      Ok(Some(LibraryKey::Edit(space.translated)))
    );
    assert_eq!(controls.page(space), Ok(Some(PageKey::Next)));
    assert_eq!(controls.writing(space), Ok(Some(Writing::Character(' '))));
  }
}
