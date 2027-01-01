//! Resolve input for layers that temporarily take keyboard focus.

use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_draw_surface::{KeyPress, KeyPressKind, PhysicalKeyPress, layer_focus::Command};
use console_input_configuration::{
  application::Registry,
  bindings::{Chord, Focus},
  panel,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
  Left,
  Right,
  Up,
  Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
  Move(Direction),
  Previous,
  Next,
  Activate,
  Cancel,
  More,
}

pub struct Controls(panel::Keys);

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    let mut services = (LocalPlaces, LocalFiles);
    let Ok(mut registry) = Registry::open(name).run(&mut services);
    let Ok(keys) = panel::configured().run(&mut registry);
    let Ok(()) = registry.publish().run(&mut services);
    Ok(Self(keys))
  }

  pub fn commands(
    &self,
    presses: impl IntoIterator<Item = PhysicalKeyPress>,
  ) -> Result<impl Iterator<Item = Command>, Never> {
    Ok(presses.into_iter().flat_map(|press| {
      let Ok(command) = self.command(press);
      command
    }))
  }

  pub fn command(&self, press: PhysicalKeyPress) -> Result<Option<Command>, Never> {
    let Ok(action) = self.action(press);
    Ok(match action {
      Some(Action::Move(Direction::Left | Direction::Up) | Action::Previous) => {
        Some(Command::Previous)
      }
      Some(Action::Move(Direction::Right | Direction::Down) | Action::Next) => {
        Some(Command::Next)
      }
      Some(Action::Activate) => Some(Command::Activate),
      Some(Action::Cancel) => Some(Command::Cancel),
      Some(Action::More) | None => None,
    })
  }

  pub fn action(&self, press: PhysicalKeyPress) -> Result<Option<Action>, Never> {
    let chord = Chord {
      code: press.code,
      depressed: press.depressed_modifiers,
    };
    let Ok(action) = self
      .0
      .command(chord, press.translated.key, Focus::Navigation);

    match action {
      panel::Command::Left => Ok(Some(Action::Move(Direction::Left))),
      panel::Command::Right => Ok(Some(Action::Move(Direction::Right))),
      panel::Command::Up => Ok(Some(Action::Move(Direction::Up))),
      panel::Command::Down => Ok(Some(Action::Move(Direction::Down))),
      panel::Command::Activate => initial(press.translated.kind, Action::Activate),
      panel::Command::Cancel => initial(press.translated.kind, Action::Cancel),
      panel::Command::More => initial(press.translated.kind, Action::More),
      panel::Command::Other => traversal(press.translated),
      panel::Command::Back
      | panel::Command::PageUp
      | panel::Command::PageDown
      | panel::Command::PreviousTab
      | panel::Command::NextTab
      | panel::Command::Prefix
      | panel::Command::Forward
      | panel::Command::Backward
      | panel::Command::Shift
      | panel::Command::Count(_) => Ok(None),
    }
  }
}

fn initial(kind: KeyPressKind, action: Action) -> Result<Option<Action>, Never> {
  Ok(match kind {
    KeyPressKind::Initial => Some(action),
    KeyPressKind::Repeated => None,
  })
}

fn traversal(key: KeyPress) -> Result<Option<Action>, Never> {
  let Ok(search) = panel::search(key);
  Ok(match search {
    panel::Search::Next => Some(Action::Next),
    panel::Search::Previous => Some(Action::Previous),
    panel::Search::Start | panel::Search::Find | panel::Search::Clear | panel::Search::Other => {
      None
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_draw_surface::Keysym;
  use console_input_configuration::bindings::Tasks;
  use console_input_event_devices::KeyCode;

  fn press(code: KeyCode, symbol: Keysym) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::unmodified(symbol);
    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: 0,
      translated,
    })
  }

  #[test]
  fn remaps_use_the_physical_chord_and_disable_the_symbol_fallback()
  -> Result<(), Box<dyn std::error::Error>> {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.console-bar.panel-activate" = "keyboard: x"
      "app.console-bar.panel-cancel" = ""
      "app.console-bar.panel-right" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("console-bar", tasks);
    let Ok(configured) = panel::configured().run(&mut registry);
    let controls = Controls(configured);
    let Ok(mut mapped) = press(KeyCode::KEY_X, Keysym::q);
    let Ok(cancel) = press(KeyCode::KEY_ESC, Keysym::Escape);
    let Ok(previous) = press(KeyCode::KEY_ENTER, Keysym::Return);
    let Ok(right) = press(KeyCode::KEY_RIGHT, Keysym::Right);
    assert_eq!(controls.command(mapped), Ok(Some(Command::Activate)));
    assert_eq!(controls.command(cancel), Ok(None));
    assert_eq!(controls.command(previous), Ok(None));
    assert_eq!(controls.command(right), Ok(None));
    mapped.translated.kind = KeyPressKind::Repeated;
    assert_eq!(controls.command(mapped), Ok(None));
    Ok(())
  }

  #[test]
  fn area_selection_keeps_directions_and_toggles_fine_motion_once() {
    let controls = Controls(panel::DEFAULTS);
    let Ok(mut more) = press(KeyCode::KEY_F18, Keysym::F18);
    let Ok(left) = press(KeyCode::KEY_LEFT, Keysym::Left);
    let Ok(up) = press(KeyCode::KEY_UP, Keysym::Up);
    assert_eq!(
      controls.action(left),
      Ok(Some(Action::Move(Direction::Left)))
    );
    assert_eq!(controls.action(up), Ok(Some(Action::Move(Direction::Up))));
    assert_eq!(controls.action(more), Ok(Some(Action::More)));
    assert_eq!(controls.command(more), Ok(None));
    more.translated.kind = KeyPressKind::Repeated;
    assert_eq!(controls.action(more), Ok(None));
  }

  #[test]
  fn tab_and_held_arrows_move_the_selection() {
    let controls = Controls(panel::DEFAULTS);
    let Ok(mut arrow) = press(KeyCode::KEY_UP, Keysym::Up);
    let Ok(mut tab) = press(KeyCode::KEY_TAB, Keysym::Tab);
    arrow.translated.kind = KeyPressKind::Repeated;
    assert_eq!(controls.command(arrow), Ok(Some(Command::Previous)));
    assert_eq!(controls.command(tab), Ok(Some(Command::Next)));
    tab.translated.modifiers = 1;
    tab.depressed_modifiers = 1;
    assert_eq!(controls.command(tab), Ok(Some(Command::Previous)));
  }
}
