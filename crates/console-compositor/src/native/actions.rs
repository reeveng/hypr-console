//! Preserve the typed operations while a script is waiting for its target session.

use super::shell::ClientWindow;
use super::*;
use crate::{Coordinates, DispatchResult, Operation, WindowAction, WindowChange};

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
  Window(String, WindowAction),
  Application(String),
  Paste(String),
  Configuration(ConfigurationStep),
  Focus(String),
  Output(String),
  ToOutput(String, String),
  Preselect(RequestedDirection),
  Beside(String, String, RequestedDirection),
  Move(String, String),
  Float(String),
  Fullscreen(String),
  Position(String, i64, i64),
  Resize(String, i64, i64, Coordinates),
  Layout(String),
  Special(String),
  Pin(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfigurationStep {
  Layouts(String),
  SwitchLayout(u32),
  Reload,
}

impl From<Operation<'_>> for Step {
  fn from(operation: Operation<'_>) -> Self {
    match operation {
      Operation::PlaceBeside {
        address,
        anchor,
        side,
      } => Self::Beside(address.to_owned(), anchor.to_owned(), side),
      Operation::Window { address, action } => Self::Window(address.to_owned(), action),
      Operation::FocusWorkspace(workspace) => Self::Focus(workspace.to_owned()),
      Operation::FocusMonitor(output) => Self::Output(output.to_owned()),
      Operation::Layout(message) => Step::Layout(message.to_owned()),
      Operation::ChangeWindow { address, change } => {
        let Ok(step) = changed_window(address, change);

        step
      }
      Operation::Preselect(side) => Step::Preselect(side),
      Operation::MoveWorkspaceToMonitor { workspace, monitor } => {
        Step::ToOutput(workspace.to_owned(), monitor.to_string())
      }
      Operation::MoveWorkspaceToOutput { workspace, output } => {
        Step::ToOutput(workspace.to_owned(), output.to_owned())
      }
    }
  }
}

fn toggled(target: String, toggle: crate::WindowToggle) -> Result<Step, Never> {
  Ok(match toggle {
    crate::WindowToggle::Floating => Step::Float(target),
    crate::WindowToggle::Fullscreen(_) => Step::Fullscreen(target),
    crate::WindowToggle::Pinned => Step::Pin(target),
  })
}

fn changed_window(address: &str, change: WindowChange<'_>) -> Result<Step, Never> {
  let target = address.to_owned();

  Ok(match change {
    WindowChange::MoveToWorkspace(name) => Step::Move(target, name.to_owned()),
    WindowChange::MoveTo(x, y) => Step::Position(target, x, y),
    WindowChange::Resize { x, y, coordinates } => Step::Resize(target, x, y, coordinates),
    WindowChange::Toggle(toggle) => return toggled(target, toggle),
  })
}

pub(crate) fn steps<'a>(
  operations: impl Iterator<Item = Operation<'a>>,
) -> Result<Vec<Step>, Never> {
  let mut steps = Vec::new();

  for operation in operations {
    match (steps.as_slice(), operation) {
      (
        [
          ..,
          Step::Window(anchor, WindowAction::Focus),
          Step::Preselect(side),
        ],
        Operation::ChangeWindow {
          address,
          change: WindowChange::MoveToWorkspace(_),
        },
      ) => {
        let drop = Step::Beside(address.to_owned(), anchor.clone(), *side);
        steps.truncate(steps.len().within_limits_subtract(2));
        steps.push(drop);
      }
      _ => steps.push(Step::from(operation)),
    }
  }

  Ok(steps)
}

pub(crate) fn result(outcome: Result<(), Error>) -> Result<DispatchResult, Never> {
  Ok(match outcome {
    Ok(()) => DispatchResult::Success,
    Err(fault) => DispatchResult::Failure(fault.to_string()),
  })
}

#[doc = "Resolve a stack before moving its first tile. Reinsertion changes geometry and focus while window identifiers stay stable."]
pub(crate) fn run_steps(at: &Path, steps: &[Step]) -> Result<(), Error> {
  match steps {
    [Step::Beside(..), Step::Beside(..), remaining @ ..] => {
      for step in remaining {
        match step {
          Step::Beside(..) => {}
          _ => return run_separately(at, steps),
        }
      }

      place_beside_batch(at, steps)
    }
    _ => run_separately(at, steps),
  }
}

fn run_separately(at: &Path, steps: &[Step]) -> Result<(), Error> {
  for step in steps {
    run_one(at, step)?;
  }

  Ok(())
}

fn place_beside_batch(at: &Path, steps: &[Step]) -> Result<(), Error> {
  let (shell, _) = snapshot(at)?;
  apply_batch(at, &shell, steps)
}

pub(super) fn apply_batch(at: &Path, shell: &Shell, steps: &[Step]) -> Result<(), Error> {
  let requests = steps
    .iter()
    .map(|step| shell.command(step))
    .collect::<Result<Vec<_>, _>>()?;

  for request in requests {
    let (answer, _) = exchange(&mut super::LocalDatagrams, at, request)?;
    applied(answer)?;
  }

  Ok(())
}

fn run_one(at: &Path, step: &Step) -> Result<(), Error> {
  let request = step_command(at, step)?;
  let (answer, _) = exchange(&mut super::LocalDatagrams, at, request)?;

  applied(answer)
}

fn configuration_command(setting: &ConfigurationStep) -> Result<Command, Error> {
  Ok(match setting {
    ConfigurationStep::Layouts(names) => Command::SetLayouts {
      layouts: names.split(',').map(str::to_owned).collect(),
    },
    ConfigurationStep::SwitchLayout(which) => Command::SwitchLayout { index: *which },
    ConfigurationStep::Reload => Command::ReloadConfiguration,
  })
}

fn step_command(at: &Path, step: &Step) -> Result<Command, Error> {
  match step {
    Step::Configuration(setting) => configuration_command(setting),
    Step::Special(name) => special_command(name),
    Step::Preselect(direction) => Ok(Command::Preselect {
      side: Some(*direction),
    }),
    Step::Layout(message) => layout(message),
    Step::Beside(..)
    | Step::Move(..)
    | Step::Resize(..)
    | Step::Paste(_)
    | Step::Window(..)
    | Step::Application(_)
    | Step::Focus(_)
    | Step::Output(_)
    | Step::ToOutput(..)
    | Step::Pin(_)
    | Step::Float(_)
    | Step::Fullscreen(_)
    | Step::Position(..) => shell_command(at, step),
  }
}

fn special_command(name: &str) -> Result<Command, Error> {
  let workspace = parse_special(name).map_err(|_| Error::InvalidWorkspace)?;

  Ok(Command::ToggleSpecialWorkspace(ToggleSpecialWorkspace {
    name: workspace,
  }))
}

fn shell_command(at: &Path, step: &Step) -> Result<Command, Error> {
  let (shell, _) = snapshot(at)?;

  shell.command(step)
}

fn layout(message: &str) -> Result<Command, Error> {
  match message {
    "preselect reset" => Ok(Command::Preselect { side: None }),
    "swapsplit" => Ok(Command::SwapSplit),
    "togglesplit" => Ok(Command::ToggleSplit),
    other => split_ratio(other),
  }
}

fn split_ratio(message: &str) -> Result<Command, Error> {
  let value = message
    .strip_prefix("splitratio ")
    .and_then(|value| value.strip_suffix(" exact"))
    .ok_or(Error::Unsupported)?;
  let ratio = value.parse().map_err(|_| Error::Unsupported)?;

  Ok(Command::SetSplitRatio { ratio })
}

impl Shell {
  pub(super) fn window(&self, address: &str) -> Result<&ClientWindow, Error> {
    self
      .windows
      .iter()
      .find(|entry| entry.identifier == address)
      .ok_or(Error::Rejected("unknown window"))
  }

  fn selector(&self, name: &str) -> Result<ControlWorkspace, Error> {
    match name {
      "empty" => {
        let list = self.workspaces()?;
        let used: std::collections::BTreeSet<_> = list
          .iter()
          .filter_map(|workspace| match workspace.windows {
            Some(0) => None,
            Some(_) | None => Some(workspace.id),
          })
          .collect();
        let id = (1..=u32::MAX)
          .find_map(|number| match used.get(&i64::from(number)) {
            Some(_) => None,
            None => Some(number),
          })
          .ok_or(Error::InvalidWorkspace)?;
        let number = std::num::NonZeroU32::new(id).ok_or(Error::InvalidWorkspace)?;
        let Ok(workspace) = ControlWorkspace::number(number);

        Ok(workspace)
      }
      other => other.parse().map_err(|_| Error::InvalidWorkspace),
    }
  }

  fn output_id(&self, name: &str) -> Result<u32, Error> {
    let displays = self.displays()?;
    let display = displays
      .into_iter()
      .find(|display| match display.connector.as_str().cmp(name) {
        core::cmp::Ordering::Equal => true,
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          display.id.to_string() == name
        }
      })
      .ok_or(Error::Rejected("unknown output"))?;
    u32::try_from(display.id).map_err(|_| Error::InvalidReply)
  }

  fn command(&self, step: &Step) -> Result<Command, Error> {
    match step {
      Step::Window(address, action) => self.window_command(address, action),
      Step::Paste(address) => self.paste_command(address),
      Step::Application(app) => self.application_command(app),
      Step::Focus(name) => self.focus_command(name),
      Step::Beside(moving, target, side) => self.beside_command((moving, target), side),
      Step::Output(name) => self.output_command(name),
      Step::ToOutput(selector, name) => self.to_output_command((selector, name)),
      Step::Move(address, name) => self.move_command((address, name)),
      Step::Pin(address) => self.pin_command(address),
      Step::Float(address) => self.float_command(address),
      Step::Fullscreen(address) => self.fullscreen_command(address),
      Step::Position(address, horizontal, vertical) => {
        self.position_command(address, (*horizontal, *vertical))
      }
      Step::Resize(address, horizontal, vertical, coordinates) => {
        self.resize_command(address, (*horizontal, *vertical), coordinates)
      }
      Step::Configuration(_) | Step::Layout(_) | Step::Special(_) | Step::Preselect(_) => {
        Err(Error::Unsupported)
      }
    }
  }

  fn window_command(&self, address: &str, action: &WindowAction) -> Result<Command, Error> {
    let window = self.window(address)?;
    let id = window.id;

    Ok(match action {
      WindowAction::Focus => Command::FocusWindow { id },
      WindowAction::Close => Command::CloseWindow { id: Some(id) },
      WindowAction::ForceQuit => Command::DisconnectWindow { id },
    })
  }

  fn paste_command(&self, address: &str) -> Result<Command, Error> {
    let target = self.window(address)?;

    Ok(Command::PasteInto { id: target.id })
  }

  fn application_command(&self, app: &str) -> Result<Command, Error> {
    let found = self
      .windows
      .iter()
      .find(|entry| entry.app_id == *app)
      .ok_or(Error::Rejected("application has no window"))?;

    Ok(Command::FocusWindow { id: found.id })
  }

  fn focus_command(&self, name: &str) -> Result<Command, Error> {
    let workspace = self.selector(name)?;

    Ok(Command::SwitchWorkspace { workspace })
  }

  fn beside_command(
    &self,
    (moving, target): (&str, &str),
    side: &RequestedDirection,
  ) -> Result<Command, Error> {
    let anchor = self.window(target)?;
    let source = self.window(moving)?;

    Ok(Command::PlaceBeside {
      id: source.id,
      anchor: anchor.id,
      side: *side,
    })
  }

  fn output_command(&self, name: &str) -> Result<Command, Error> {
    let output = self.output_id(name)?;

    Ok(Command::FocusOutput { output })
  }

  fn to_output_command(&self, (selector, name): (&str, &str)) -> Result<Command, Error> {
    let output = self.output_id(name)?;
    let workspace = self.selector(selector)?;

    Ok(Command::WorkspaceToOutput { workspace, output })
  }

  fn move_command(&self, (address, name): (&str, &str)) -> Result<Command, Error> {
    let target = self.window(address)?;
    let workspace = self.selector(name)?;

    Ok(Command::MoveWindowToWorkspace {
      id: Some(target.id),
      workspace,
      visit: RequestedVisit::Stay,
    })
  }

  fn pin_command(&self, address: &str) -> Result<Command, Error> {
    let target = self.window(address)?;

    Ok(Command::TogglePinned {
      id: Some(target.id),
    })
  }

  fn float_command(&self, address: &str) -> Result<Command, Error> {
    let target = self.window(address)?;

    Ok(Command::ToggleFloating {
      id: Some(target.id),
    })
  }

  fn fullscreen_command(&self, address: &str) -> Result<Command, Error> {
    let target = self.window(address)?;

    Ok(Command::ToggleFullscreen {
      id: Some(target.id),
    })
  }

  fn position_command(
    &self,
    address: &str,
    (horizontal, vertical): (i64, i64),
  ) -> Result<Command, Error> {
    let window = self.window(address)?;
    let x = coordinate(horizontal)?;
    let y = coordinate(vertical)?;

    Ok(Command::SetFloatingGeometry {
      id: Some(window.id),
      x,
      y,
      width: window.width,
      height: window.height,
    })
  }

  fn resize_command(
    &self,
    address: &str,
    (horizontal, vertical): (i64, i64),
    coordinates: &Coordinates,
  ) -> Result<Command, Error> {
    let window = self.window(address)?;
    let width = coordinate(horizontal)?;
    let height = coordinate(vertical)?;

    match coordinates {
      Coordinates::Absolute => Ok(Command::SetFloatingGeometry {
        id: Some(window.id),
        x: window.x,
        y: window.y,
        width,
        height,
      }),
      Coordinates::Relative => self.relative_resize(window, (width, height)),
    }
  }

  fn relative_resize(
    &self,
    window: &ClientWindow,
    (width, height): (i32, i32),
  ) -> Result<Command, Error> {
    match window.floating {
      Selection::Active => Ok(Command::SetFloatingGeometry {
        id: Some(window.id),
        x: window.x,
        y: window.y,
        width: window.width.within_limits_add(width),
        height: window.height.within_limits_add(height),
      }),
      Selection::Inactive => Ok(Command::ResizeWindow {
        id: Some(window.id),
        x: width,
        y: height,
      }),
    }
  }
}

fn coordinate(value: i64) -> Result<i32, Error> {
  i32::try_from(value).map_err(|_| Error::Rejected("invalid window geometry"))
}
