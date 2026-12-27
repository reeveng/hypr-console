//! Configured operations and sequences encoded by the compositor backend.

use console_core_never::Never;

use crate::lua::{self, Exec};
use crate::{
  Action, BindingFlag, Carrying, Coordinates, DispatchResult, Effect, FullscreenMode,
  LaunchRules, Request, RequestedDirection, WindowAction, onto, request, socket,
};

pub type Operation<'a> = DesktopOperation<&'a str>;
pub type WindowChange<'a> = WindowEdit<&'a str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEdit<Text> {
  MoveToWorkspace(Text),
  MoveTo(i64, i64),
  Resize {
    x: i64,
    y: i64,
    coordinates: Coordinates,
  },
  ToggleFloating,
  TogglePinned,
  ToggleFullscreen(FullscreenMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopOperation<Text> {
  PlaceBeside {
    address: Text,
    anchor: Text,
    side: RequestedDirection,
  },
  Window {
    address: Text,
    action: WindowAction,
  },
  ChangeWindow {
    address: Text,
    change: WindowEdit<Text>,
  },
  FocusWorkspace(Text),
  FocusMonitor(Text),
  Layout(Text),
  MoveWorkspaceToMonitor {
    workspace: Text,
    monitor: i64,
  },
  MoveWorkspaceToOutput {
    workspace: Text,
    output: Text,
  },
  Preselect(RequestedDirection),
}

impl<Text> DesktopOperation<Text> {
  fn map<'a, Other>(
    &'a self,
    mut convert: impl FnMut(&'a Text) -> Other,
  ) -> Result<DesktopOperation<Other>, Never> {
    Ok(match self {
      Self::PlaceBeside {
        address,
        anchor,
        side,
      } => DesktopOperation::PlaceBeside {
        address: convert(address),
        anchor: convert(anchor),
        side: *side,
      },
      Self::Window { address, action } => DesktopOperation::Window {
        address: convert(address),
        action: *action,
      },
      Self::ChangeWindow { address, change } => {
        let Ok(mapped) = mapped_change(change, &mut convert);

        DesktopOperation::ChangeWindow {
          address: convert(address),
          change: mapped,
        }
      }
      Self::FocusWorkspace(name) => DesktopOperation::FocusWorkspace(convert(name)),
      DesktopOperation::FocusMonitor(name) => DesktopOperation::FocusMonitor(convert(name)),
      DesktopOperation::Layout(message) => DesktopOperation::Layout(convert(message)),
      DesktopOperation::MoveWorkspaceToMonitor { workspace, monitor } => {
        DesktopOperation::MoveWorkspaceToMonitor {
          workspace: convert(workspace),
          monitor: *monitor,
        }
      }
      DesktopOperation::MoveWorkspaceToOutput { workspace, output } => {
        DesktopOperation::MoveWorkspaceToOutput {
          workspace: convert(workspace),
          output: convert(output),
        }
      }
      DesktopOperation::Preselect(side) => DesktopOperation::Preselect(*side),
    })
  }
}

fn mapped_change<'a, Text, Other>(
  change: &'a WindowEdit<Text>,
  convert: &mut impl FnMut(&'a Text) -> Other,
) -> Result<WindowEdit<Other>, Never> {
  Ok(match change {
    WindowEdit::MoveToWorkspace(name) => WindowEdit::MoveToWorkspace(convert(name)),
    WindowEdit::MoveTo(x, y) => WindowEdit::MoveTo(*x, *y),
    WindowEdit::Resize { x, y, coordinates } => WindowEdit::Resize {
      x: *x,
      y: *y,
      coordinates: *coordinates,
    },
    WindowEdit::ToggleFloating => WindowEdit::ToggleFloating,
    WindowEdit::TogglePinned => WindowEdit::TogglePinned,
    WindowEdit::ToggleFullscreen(mode) => WindowEdit::ToggleFullscreen(*mode),
  })
}

impl Operation<'_> {
  fn statement(self) -> Result<String, Never> {
    let Ok(dispatcher) = match self {
      Self::PlaceBeside {
        address,
        anchor,
        side,
      } => return lua::place_beside(address, lua::Anchor(anchor), side),
      Self::Window { address, action } => action.dispatcher(address),
      Self::ChangeWindow { address, change } => change.dispatcher(address),
      Self::FocusWorkspace(name) => onto(name, Carrying::None),
      Self::Layout(message) => lua::layout(message),
      Self::FocusMonitor(monitor) => focused_monitor(monitor),
      Self::MoveWorkspaceToMonitor { workspace, monitor } => {
        lua::move_workspace_to_monitor(lua::WorkspaceMove {
          workspace,
          monitor: &monitor.to_string(),
        })
      }
      Self::MoveWorkspaceToOutput { workspace, output } => {
        lua::move_workspace_to_monitor(lua::WorkspaceMove {
          workspace,
          monitor: output,
        })
      }
      Self::Preselect(side) => {
        let Ok(message) = preselect_message(side);

        lua::layout(message)
      }
    };

    lua::dispatch(&dispatcher)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn apply<CompositorConnection: socket::Connection>(
    self,
  ) -> impl Effect<DispatchResult, Never, CompositorConnection> {
    move |connection: &mut CompositorConnection| {
      let Ok(script) = Script::operations(&[self]);

      script.run().run(connection)
    }
  }
}

fn focused_monitor(monitor: &str) -> Result<String, Never> {
  let Ok(monitor_2) = lua::quote(monitor);

  Ok(format!(
    "hl.dsp.focus({{ monitor = {monitor} }})",
    monitor = monitor_2
  ))
}

fn preselect_message(side: RequestedDirection) -> Result<&'static str, Never> {
  Ok(match side {
    RequestedDirection::Left => "preselect l",
    RequestedDirection::Right => "preselect r",
    RequestedDirection::Up => "preselect u",
    RequestedDirection::Down => "preselect d",
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script(Source);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
  Operations(Vec<DesktopOperation<Box<str>>>),
  Hyprland(String),
}

impl Script {
  pub fn operations(operations: &[Operation<'_>]) -> Result<Self, Never> {
    let owned = operations
      .iter()
      .map(|operation| {
        let Ok(copy) = operation.map(|text| Box::from(*text));

        copy
      })
      .collect();

    Ok(Self(Source::Operations(owned)))
  }

  pub(crate) fn from_lua(lua: String) -> Result<Self, Never> {
    Ok(Self(Source::Hyprland(lua)))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn run<CompositorConnection: socket::Connection>(
    &self,
  ) -> impl Effect<DispatchResult, Never, CompositorConnection> {
    move |connection: &mut CompositorConnection| {
      let Ok(endpoint) = connection.native_control();

      match (endpoint, &self.0) {
        (Some(at), Source::Operations(operations)) => {
          let borrowed = operations.iter().map(|operation| {
            let Ok(view) = operation.borrowed();

            view
          });
          let Ok(steps) = crate::native::steps(borrowed);

          crate::native::result(crate::native::run_steps(&at, &steps))
        }
        (Some(_), Source::Hyprland(_)) => {
          crate::native::result(Err(crate::native::Error::Unsupported))
        }
        (None, _) => request(Request::Script, &self.to_string()).run(connection),
      }
    }
  }
}

impl DesktopOperation<Box<str>> {
  fn borrowed(&self) -> Result<Operation<'_>, Never> {
    self.map(Box::as_ref)
  }
}

impl std::fmt::Display for Script {
  fn fmt(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let operations = match &self.0 {
      Source::Hyprland(lua) => return format.write_str(lua),
      Source::Operations(operations) => operations,
    };
    let mut separator = "";

    for operation in operations {
      let Ok(borrowed) = operation.borrowed();
      let Ok(statement) = borrowed.statement();
      format.write_str(separator)?;
      format.write_str(&statement)?;
      separator = " ";
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn launch<CompositorConnection: socket::Connection>(
  command: &str,
  rules: &LaunchRules,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(socket) => {
        let Ok(words) = console_applications::words::split(command);
        let (executable, arguments) = match words.as_deref().and_then(<[String]>::split_first) {
          Some(parts) => parts,
          None => return Ok(DispatchResult::Failure("invalid saved command".to_owned())),
        };
        let Ok(mut program) =
          console_core_external_programs::command_for(std::path::Path::new(executable));
        program.args(arguments);

        return crate::native::start_with_rules(program, &socket, rules);
      }
      None => {}
    }

    let Ok(script) = lua::exec(command, Exec::WithRules(rules));

    request(Request::Script, &script).run(connection)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingAction<'a> {
  Run(&'a str),
  Dispatch(Action),
}

pub struct Binding<'a> {
  pub keys: &'a str,
  pub description: &'a str,
  pub action: BindingAction<'a>,
  pub flags: &'a [BindingFlag],
}

impl Binding<'_> {
  pub fn script(self) -> Result<Script, Never> {
    let Ok(dispatcher) = match self.action {
      BindingAction::Run(command) => lua::exec(command, Exec::Dispatcher),
      BindingAction::Dispatch(action) => action.dispatcher(),
    };
    let Ok(lua) = lua::bind(lua::Binding {
      keys: self.keys,
      dispatcher: &dispatcher,
      description: self.description,
      flags: self.flags,
    });

    Script::from_lua(lua)
  }
}

pub fn unbind(keys: &str) -> Result<Script, Never> {
  let Ok(lua) = lua::unbind(keys);

  Script::from_lua(lua)
}
