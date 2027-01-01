//! Resolve the actions a surface handles once when it opens. The compositor
//! supplies the physical key and depressed modifiers for shortcuts, alongside
//! the translated key for text entry. Never infer one from the other.

use console_operating_system_atomic_writes::{Effect, Reader, Stored};
use console_core_never::Never;
use std::path::Path;

use console_input_bindings::Shortcut;
pub use console_input_bindings::{Binding, Input, Tasks};

pub type Bound = (Input, &'static [&'static str], &'static str);

#[derive(Clone, Copy)]
pub struct Job {
  pub slug: &'static str,
  pub defaults: &'static [Bound],
}

const SUPER: &[&str] = &["super"];

pub const FOCUS_LEFT: Job = Job {
  slug: "focus-left",
  defaults: &[
    (Input::Keyboard, SUPER, "left"),
    (Input::Keyboard, SUPER, "h"),
  ],
};
pub const FOCUS_RIGHT: Job = Job {
  slug: "focus-right",
  defaults: &[
    (Input::Keyboard, SUPER, "right"),
    (Input::Keyboard, SUPER, "l"),
  ],
};
pub const FOCUS_UP: Job = Job {
  slug: "focus-up",
  defaults: &[
    (Input::Keyboard, SUPER, "up"),
    (Input::Keyboard, SUPER, "k"),
  ],
};
pub const FOCUS_DOWN: Job = Job {
  slug: "focus-down",
  defaults: &[
    (Input::Keyboard, SUPER, "down"),
    (Input::Keyboard, SUPER, "j"),
  ],
};

pub trait KeyConfiguration {
  fn bindings(&self, job: Job) -> Result<Vec<Binding>, Never>;
}

impl KeyConfiguration for Tasks {
  fn bindings(&self, job: Job) -> Result<Vec<Binding>, Never> {
    let Ok(overrides) = self.bound(job.slug);

    match overrides {
      Some(configured) => Ok(configured.to_vec()),
      None => defaults(job.defaults),
    }
  }
}

pub fn defaults(bound: &[Bound]) -> Result<Vec<Binding>, Never> {
  bound
    .iter()
    .map(|(on, held, key)| Binding::chord(*on, held, key))
    .collect()
}

#[must_use = "this effect does nothing until it is run"]
pub fn for_home<Files: Reader>(home: &Path) -> impl Effect<Tasks, Never, Files> {
  move |files: &mut Files| {
    let Ok(path) = console_input_bindings::path_in(home);
    let Ok(stored) = console_operating_system_atomic_writes::read(&path).run(files);

    match stored {
      Stored::Text(text) => match Tasks::read(&text) {
        Ok(tasks) => return Ok(tasks),
        Err(fault) => console_core_logging::warn!("{}: {fault}", path.display()),
      },
      Stored::Failed(fault) => console_core_logging::warn!("{}: {fault}", path.display()),
      Stored::Absent => {}
    }

    Ok(Tasks::default())
  }
}

#[derive(Clone, Copy)]
pub enum Focus {
  Navigation,
  Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
  pub code: u32,
  pub depressed: u32,
}

pub struct Shortcuts<Action> {
  keys: Vec<((u32, u64), Action)>,
}

pub(crate) enum Registration {
  Added,
  AlreadyBound,
  Unsupported,
}

#[must_use = "this effect does nothing until it is run"]
pub fn shortcuts<Action: Copy, Configuration: KeyConfiguration, const N: usize>(
  actions: [(Job, Action); N],
) -> impl Effect<Shortcuts<Action>, Never, Configuration> {
  move |configuration: &mut Configuration| {
    let mut shortcuts = Shortcuts::default();

    for (job, action) in actions {
      let Ok(bindings) = configuration.bindings(job);

      for binding in bindings {
        let Ok(_) = shortcuts.insert(&binding, action);
      }
    }

    Ok(shortcuts)
  }
}

impl<Action> Default for Shortcuts<Action> {
  fn default() -> Self {
    Self { keys: Vec::new() }
  }
}

impl<Action: Copy> Shortcuts<Action> {
  pub(crate) fn insert(
    &mut self,
    binding: &Binding,
    action: Action,
  ) -> Result<Registration, Never> {
    let chord = match Shortcut.keyboard(binding) {
      Ok(Some(key)) => (u32::from(key.code.0), key.held),
      Ok(None) => return Ok(Registration::Unsupported),
      Err(_invalid_chord) => return Ok(Registration::Unsupported),
    };
    let Ok(existing) = self.assigned(chord);

    match existing {
      Some(_) => Ok(Registration::AlreadyBound),
      None => {
        self.keys.push((chord, action));
        Ok(Registration::Added)
      }
    }
  }

  fn assigned(&self, chord: (u32, u64)) -> Result<Option<Action>, Never> {
    console_operating_system_atomic_writes::run_shared(crate::lookup(chord), self.keys.as_slice())
  }

  #[doc = "Leave Shift and AltGr available for typing in text fields."]
  pub fn action(&self, press: Chord, focus: Focus) -> Result<Option<Action>, Never> {
    const COMMANDS: u32 = (1 << 2) | (1 << 3) | (1 << 6);

    match (focus, press.depressed & COMMANDS) {
      (Focus::Text, 0) => return Ok(None),
      (Focus::Text, _) | (Focus::Navigation, _) => {}
    }

    self.assigned((press.code, u64::from(press.depressed)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_input_event_devices::KeyCode;

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  enum Move {
    Back,
    Forward,
  }

  const ACTIONS: [(Job, Move); 2] = [(FOCUS_LEFT, Move::Back), (FOCUS_RIGHT, Move::Forward)];

  #[test]
  fn an_unbound_job_stays_empty_and_an_omitted_job_keeps_its_defaults()
  -> Result<(), console_input_bindings::Unbound> {
    let mut tasks = Tasks::read("[jobs]\nfocus-left = ''")?;
    let Ok(map) = shortcuts(ACTIONS).run(&mut tasks);

    for (key, expected) in [
      (KeyCode::KEY_LEFT, None),
      (KeyCode::KEY_H, None),
      (KeyCode::KEY_RIGHT, Some(Move::Forward)),
      (KeyCode::KEY_L, Some(Move::Forward)),
    ] {
      assert_eq!(
        map.action(
          Chord {
            code: u32::from(key.0),
            depressed: 64
          },
          Focus::Navigation
        ),
        Ok(expected)
      );
    }

    Ok(())
  }

  #[test]
  fn text_fields_keep_letters_even_when_navigation_uses_them()
  -> Result<(), console_input_bindings::Unbound> {
    let mut tasks = Tasks::read(
      "[jobs]\nfocus-left = ['keyboard: h', 'keyboard: shift + h', 'keyboard: super + h']",
    )?;
    let Ok(map) = shortcuts(ACTIONS).run(&mut tasks);
    let code = u32::from(KeyCode::KEY_H.0);

    for mask in [0, 1] {
      assert_eq!(
        map.action(
          Chord {
            code,
            depressed: mask
          },
          Focus::Navigation
        ),
        Ok(Some(Move::Back))
      );
      assert_eq!(
        map.action(
          Chord {
            code,
            depressed: mask
          },
          Focus::Text
        ),
        Ok(None)
      );
    }

    assert_eq!(
      map.action(
        Chord {
          code,
          depressed: 64
        },
        Focus::Text
      ),
      Ok(Some(Move::Back))
    );
    assert_eq!(
      map.action(
        Chord {
          code,
          depressed: 65
        },
        Focus::Text
      ),
      Ok(None)
    );
    Ok(())
  }
}
