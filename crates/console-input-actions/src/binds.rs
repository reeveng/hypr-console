//! Translate configured keyboard chords to the bindings the compositor should hold.

use console_compositor::{BindingFlag, Script, TileChange, TileEdge};
use console_core_never::Never;
use console_input_bindings::bound::KeyboardChord;
use console_input_bindings::{Binding, Shortcut};

use crate::actions::{ButtonPress, LockBehavior, MappedTask, RepeatMode, Table};
use crate::effect::{self, CompositorAction};

pub const COLUMN: &str = " [column]";
pub const NATIVE: &str = " [dispatcher]";
pub const ON: &str = "on";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BindingAction {
  Run(String),
  Dispatch(CompositorAction),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyBinding {
  pub shortcut: console_compositor::native::Shortcut,
  pub pressed: effect::Effect,
  pub keys: String,
  pub held: u64,
  pub action: BindingAction,
  pub about: String,
  pub locked: LockBehavior,
  pub repeats: RepeatMode,
}

impl KeyBinding {
  pub fn description(&self) -> Result<String, Never> {
    Ok(match self.action {
      BindingAction::Run(_) => self.about.clone(),
      BindingAction::Dispatch(CompositorAction::Tile(TileChange::Place {
        edge: TileEdge::Beside,
        ..
      })) => {
        format!("{}{COLUMN}", self.about)
      }
      BindingAction::Dispatch(_) => format!("{}{NATIVE}", self.about),
    })
  }

  pub fn bind_command(&self) -> Result<Script, Never> {
    let Ok(description) = self.description();
    let action = match &self.action {
      BindingAction::Run(command) => console_compositor::BindingAction::Run(command),
      BindingAction::Dispatch(action) => console_compositor::BindingAction::Dispatch(*action),
    };
    let Ok(flags) = bind_flags(self.locked, self.repeats);

    console_compositor::Binding {
      keys: &self.keys,
      description: &description,
      action,
      flags: &flags,
    }
    .script()
  }

  pub fn unbind_command(&self) -> Result<Script, Never> {
    console_compositor::unbind(&self.keys)
  }
}

fn bind_flags(locked: LockBehavior, repeats: RepeatMode) -> Result<Vec<BindingFlag>, Never> {
  let mut flags = Vec::new();

  match locked {
    LockBehavior::EvenThen => flags.push(BindingFlag::Locked),
    LockBehavior::Unlocked => {}
  }

  match repeats {
    RepeatMode::WhileHeld => flags.push(BindingFlag::Repeating),
    RepeatMode::Once => {}
  }

  Ok(flags)
}

pub fn desired_binds(table: &Table) -> Result<Vec<KeyBinding>, Never> {
  let Ok(every) = table.every();
  let mut wanted: Vec<KeyBinding> = Vec::new();

  for (job, bound) in every {
    for one in bound {
      let Ok(step) = one_bind(job, one);

      match step {
        BindStep::Skip => {}
        BindStep::Keep(binding) => wanted.push(binding),
      }
    }
  }

  Ok(wanted)
}

enum BindStep {
  Skip,
  Keep(KeyBinding),
}

fn one_bind(job: &MappedTask, one: &Binding) -> Result<BindStep, Never> {
  match Shortcut.keyboard(one) {
    Ok(Some(chord)) => keyboard_bind(job, chord),
    Ok(None) => Ok(BindStep::Skip),
    Err(_invalid_chord) => Ok(BindStep::Skip),
  }
}

fn keyboard_bind(job: &MappedTask, chord: KeyboardChord<'_>) -> Result<BindStep, Never> {
  let keys = match chord.compositor() {
    Ok(keys) => keys,
    Err(_unrecognized_modifier) => return Ok(BindStep::Skip),
  };
  let Ok(does) = job.action.does(ButtonPress::Down);

  match does {
    Some(action) => pressed_action(job, keys, chord.held, chord.code.0, action),
    None => Ok(BindStep::Skip),
  }
}

fn pressed_action(
  job: &MappedTask,
  keys: String,
  held: u64,
  code: u16,
  pressed: effect::Effect,
) -> Result<BindStep, Never> {
  let action = match &pressed {
    effect::Effect::Run(arguments) => {
      let Ok(words) = console_core_shells::join(arguments);

      BindingAction::Run(words)
    }
    effect::Effect::Dispatch(action) => BindingAction::Dispatch(*action),
    effect::Effect::Frame(_) | effect::Effect::Tell(_) | effect::Effect::Input(_) => {
      return Ok(BindStep::Skip);
    }
  };
  let Ok(locked) = job.action.locked();
  let Ok(repeats) = job.action.repeats();
  let Ok(about) = bind_name(job, &keys);

  Ok(BindStep::Keep(KeyBinding {
    shortcut: console_compositor::native::Shortcut {
      code,
      held,
      about: Box::from(about.as_str()),
      locked,
      repeating: repeats,
    },
    pressed,
    keys,
    held,
    action,
    about,
    locked,
    repeats,
  }))
}

fn bind_name(job: &MappedTask, keys: &str) -> Result<String, Never> {
  Ok(format!("{} {ON} {keys}", job.slug))
}
