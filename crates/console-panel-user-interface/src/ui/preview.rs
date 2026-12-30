//! Keyboard input for a preview with a strip of selectable sources.

use crate::keys::{
  self, TabMotion,
  application::{Registry, register},
  bindings::{Chord, Focus, Input::Keyboard, Job, Shortcuts},
  panel::{self, Command},
};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_draw_surface::PhysicalKeyPress;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
  Close,
  Retry,
  Activate,
  Switch(TabMotion),
  Step(i32),
}

const JOBS: [(Job, &str, Action); 2] = [
  (
    Job {
      slug: "close-preview",
      defaults: &[(Keyboard, &[], "q")],
    },
    "Close preview",
    Action::Close,
  ),
  (
    Job {
      slug: "retry-preview",
      defaults: &[(Keyboard, &[], "r")],
    },
    "Retry preview",
    Action::Retry,
  ),
];

pub struct Controls {
  panel: panel::Keys,
  shortcuts: Shortcuts<Action>,
}

impl Controls {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    keys::with_registry(name, Self::configured())
  }

  #[must_use]
  fn configured() -> impl Effect<Self, Never, Registry> {
    |registry: &mut Registry| {
      let Ok(panel) = panel::configured().run(registry);
      let Ok(shortcuts) = register(JOBS).run(registry);
      Ok(Self { panel, shortcuts })
    }
  }

  pub fn action(&self, press: PhysicalKeyPress) -> Result<Option<Action>, Never> {
    let code = press.code;
    let held = press.depressed_modifiers;
    let Ok(shortcut) = self.shortcuts.action(
      Chord {
        code,
        depressed: held,
      },
      Focus::Navigation,
    );

    match shortcut {
      Some(action) => Ok(Some(action)),
      None => {
        let Ok(command) = self.panel.command(
          Chord {
            code,
            depressed: held,
          },
          press.translated.key,
          Focus::Navigation,
        );
        Self::from_panel(command)
      }
    }
  }

  fn from_panel(command: Command) -> Result<Option<Action>, Never> {
    Ok(match command {
      Command::Back => Some(Action::Close),
      Command::Activate => Some(Action::Activate),
      Command::Left | Command::PageUp => Some(Action::Step(-1)),
      Command::Right | Command::PageDown => Some(Action::Step(1)),
      Command::Cancel
      | Command::More
      | Command::Down
      | Command::Up
      | Command::PreviousTab
      | Command::NextTab
      | Command::Prefix
      | Command::Forward
      | Command::Backward
      | Command::Shift
      | Command::Count(_)
      | Command::Other => {
        let Ok(motion) = keys::tab_motion(command);
        motion.map(Action::Switch)
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::bindings::Tasks;
  use console_draw_surface::{KeyPress, Keysym};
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
  fn configured_tabs_wrap_and_arrows_step_independently() -> Result<(), Box<dyn std::error::Error>>
  {
    let tasks = Tasks::read(
      r#"[jobs]
      "app.preview.panel-next-tab" = "keyboard: x"
      "app.preview.close-preview" = ""
      "app.preview.panel-activate" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("preview", tasks);
    let Ok(controls) = Controls::configured().run(&mut registry);
    let Ok(next) = press(KeyCode::KEY_X, Keysym::q);
    let Ok(arrow) = press(KeyCode::KEY_RIGHT, Keysym::Right);
    let Ok(close) = press(KeyCode::KEY_Q, Keysym::q);
    let Ok(activate) = press(KeyCode::KEY_ENTER, Keysym::Return);

    assert_eq!(
      controls.action(next),
      Ok(Some(Action::Switch(TabMotion::Next)))
    );
    assert_eq!(controls.action(arrow), Ok(Some(Action::Step(1))));
    assert_eq!(controls.action(close), Ok(None));
    assert_eq!(controls.action(activate), Ok(None));
    Ok(())
  }
}
