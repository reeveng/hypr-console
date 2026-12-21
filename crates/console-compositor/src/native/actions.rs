//! Preserve the typed operations while a script is waiting for its target session.

use super::shell::ClientWindow;
use super::*;
use crate::{Coordinates, DispatchResult, Operation, WindowAction, WindowChange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
  Window(String, WindowAction),
  Application(String),
  Paste(String),
  Layouts(String),
  SwitchLayout(u32),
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
  Reload,
  Pin(String),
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
      Operation::Layout(message) => Self::Layout(message.to_owned()),
      Operation::ChangeWindow { address, change } => {
        let target = address.to_owned();

        match change {
          WindowChange::MoveToWorkspace(name) => Self::Move(target, name.to_owned()),
          WindowChange::MoveTo(x, y) => Self::Position(target, x, y),
          WindowChange::Resize { x, y, coordinates } => Self::Resize(target, x, y, coordinates),
          WindowChange::ToggleFloating => Self::Float(target),
          WindowChange::ToggleFullscreen(_) => Self::Fullscreen(target),
          WindowChange::TogglePinned => Self::Pin(target),
        }
      }
      Operation::Preselect(side) => Self::Preselect(side),
      Operation::MoveWorkspaceToMonitor { workspace, monitor } => {
        Self::ToOutput(workspace.to_owned(), monitor.to_string())
      }
      Operation::MoveWorkspaceToOutput { workspace, output } => {
        Self::ToOutput(workspace.to_owned(), output.to_owned())
      }
    }
  }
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
        steps.truncate(steps.len().saturating_sub(2));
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
  let placements = steps.iter().all(|step| matches!(step, Step::Beside(..)));

  match (steps, placements) {
    ([_, _, ..], true) => {
      let (shell, _) = snapshot(at)?;
      let requests = steps
        .iter()
        .map(|step| shell.command(step))
        .collect::<Result<Vec<_>, _>>()?;

      for request in requests {
        let (answer, _) = exchange(&mut super::LocalDatagrams, at, request)?;
        applied(answer)?;
      }

      return Ok(());
    }
    ([], _) | ([_], _) | ([_, _, ..], false) => {}
  }

  for step in steps {
    let request = match step {
      Step::Layouts(names) => Command::SetLayouts {
        layouts: names.split(',').map(str::to_owned).collect(),
      },
      Step::SwitchLayout(which) => Command::SwitchLayout { index: *which },
      Step::Reload => Command::ReloadConfiguration,
      Step::Special(name) => {
        let workspace = parse_special(name).map_err(|_| Error::InvalidWorkspace)?;

        Command::ToggleSpecialWorkspace(ToggleSpecialWorkspace { name: workspace })
      }
      Step::Preselect(direction) => {
        let side = *direction;
        Command::Preselect { side: Some(side) }
      }
      Step::Layout(message) => layout(message)?,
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
      | Step::Position(..) => {
        let (shell, _) = snapshot(at)?;
        shell.command(step)?
      }
    };
    let (answer, _) = exchange(&mut super::LocalDatagrams, at, request)?;
    applied(answer)?;
  }

  Ok(())
}

fn layout(message: &str) -> Result<Command, Error> {
  match message {
    "preselect reset" => Ok(Command::Preselect { side: None }),
    "swapsplit" => Ok(Command::SwapSplit),
    "togglesplit" => Ok(Command::ToggleSplit),
    other => {
      let value = other
        .strip_prefix("splitratio ")
        .and_then(|value| value.strip_suffix(" exact"))
        .ok_or(Error::Unsupported)?;
      let ratio = value.parse().map_err(|_| Error::Unsupported)?;
      Ok(Command::SetSplitRatio { ratio })
    }
  }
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
          .filter(|workspace| workspace.windows != Some(0))
          .map(|workspace| workspace.id)
          .collect();
        let id = (1..=u32::MAX)
          .find(|number| !used.contains(&i64::from(*number)))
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
      .find(|display| display.connector == name || display.id.to_string() == name)
      .ok_or(Error::Rejected("unknown output"))?;
    u32::try_from(display.id).map_err(|_| Error::InvalidReply)
  }

  fn command(&self, step: &Step) -> Result<Command, Error> {
    Ok(match step {
      Step::Window(address, action) => {
        let window = self.window(address)?;
        let id = window.id;

        match action {
          WindowAction::Focus => Command::FocusWindow { id },
          WindowAction::Close => Command::CloseWindow { id: Some(id) },
          WindowAction::ForceQuit => Command::DisconnectWindow { id },
        }
      }
      Step::Paste(address) => {
        let target = self.window(address)?;
        Command::PasteInto { id: target.id }
      }
      Step::Application(app) => {
        let found = self
          .windows
          .iter()
          .find(|entry| entry.app_id == *app)
          .ok_or(Error::Rejected("application has no window"))?;
        Command::FocusWindow { id: found.id }
      }
      Step::Focus(name) => {
        let workspace = self.selector(name)?;
        Command::SwitchWorkspace { workspace }
      }
      Step::Beside(moving, target, side) => {
        let direction = *side;
        let anchor = self.window(target)?;
        let source = self.window(moving)?;
        Command::PlaceBeside {
          id: source.id,
          anchor: anchor.id,
          side: direction,
        }
      }
      Step::Output(name) => {
        let output = self.output_id(name)?;
        Command::FocusOutput { output }
      }
      Step::ToOutput(selector, name) => {
        let output = self.output_id(name)?;
        let workspace = self.selector(selector)?;
        Command::WorkspaceToOutput { workspace, output }
      }
      Step::Move(address, name) => {
        let target = self.window(address)?;
        let id = target.id;
        let workspace = self.selector(name)?;
        Command::MoveWindowToWorkspace {
          id: Some(id),
          workspace,
          visit: RequestedVisit::Stay,
        }
      }
      Step::Pin(address) => {
        let target = self.window(address)?;
        Command::TogglePinned {
          id: Some(target.id),
        }
      }
      Step::Float(address) => {
        let target = self.window(address)?;
        let id = target.id;
        Command::ToggleFloating { id: Some(id) }
      }
      Step::Fullscreen(address) => {
        let target = self.window(address)?;
        let id = target.id;
        Command::ToggleFullscreen { id: Some(id) }
      }
      Step::Position(address, horizontal, vertical) => {
        let window = self.window(address)?;
        let x = coordinate(*horizontal)?;
        let y = coordinate(*vertical)?;
        Command::SetFloatingGeometry {
          id: Some(window.id),
          x,
          y,
          width: window.width,
          height: window.height,
        }
      }
      Step::Resize(address, horizontal, vertical, coordinates) => {
        let window = self.window(address)?;
        let width = coordinate(*horizontal)?;
        let height = coordinate(*vertical)?;
        let (new_width, new_height) = match coordinates {
          Coordinates::Absolute => (width, height),
          Coordinates::Relative => match window.floating {
            Selection::Active => (
              window.width.saturating_add(width),
              window.height.saturating_add(height),
            ),
            Selection::Inactive => {
              return Ok(Command::ResizeWindow {
                id: Some(window.id),
                x: width,
                y: height,
              });
            }
          },
        };
        Command::SetFloatingGeometry {
          id: Some(window.id),
          x: window.x,
          y: window.y,
          width: new_width,
          height: new_height,
        }
      }
      Step::Layouts(_)
      | Step::SwitchLayout(_)
      | Step::Reload
      | Step::Layout(_)
      | Step::Special(_)
      | Step::Preselect(_) => return Err(Error::Unsupported),
    })
  }
}

fn coordinate(value: i64) -> Result<i32, Error> {
  i32::try_from(value).map_err(|_| Error::Rejected("invalid window geometry"))
}
