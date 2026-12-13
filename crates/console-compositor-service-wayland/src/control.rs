//! The scripting boundary is a versioned JSON request/reply API over a Unix
//! datagram socket. A sender binds its own address to receive its reply.

use crate::binding_spec::{
  RequestedBinding, RequestedDirection, RequestedVisit, parsed_bindings,
};
use crate::configuration::Configuration;
use crate::desktop::output::{
  AvailableMode, OutputChange, OutputChangeError, OutputConfigurationSnapshot, OutputSnapshot,
};
use crate::desktop::{
  ActionError, Desktop, DesktopAction, LayerSnapshot, Navigation, Rejected, Target,
  WindowSnapshot, WorkspaceSnapshot,
};
use crate::host::BoundPath;
use crate::workspace_spec::{ControlWorkspace, RequestedSpecial};
use console_compositor_core::WindowMode;
use console_compositor_core::output::{DisplayScale, InvalidScale, OutputId, Power};
use console_compositor_core::session::Protection;
use console_compositor_layout::workspaces::{Direction, SpecialWorkspace, Visit};
use console_core_atomic_writes::{Reader, filesystem::FileSystem};
use console_core_finite_numbers::FiniteF32;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_screen_orientation::{ParseError, Transform};
use console_operating_system_linux::unix_datagram::{self, Datagrams};
use console_operating_system_linux::{Effect, run_shared};
use serde::{Deserialize, Serialize};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};

const VERSION: u16 = 1;
pub const CONTROL_ENV: &str = "CONSOLE_COMPOSITOR_CONTROL";

#[must_use]
pub fn path(display: &Path) -> Result<PathBuf, Never> {
  let mut path = display.as_os_str().to_os_string();
  path.push(".control");

  Ok(PathBuf::from(path))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
  version: u16,
  request: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
  Outputs,
  OutputConfigurations,
  ConfigureOutput {
    output: u32,
    connector: String,
    settings: RequestedOutputConfiguration,
  },
  FocusOutput {
    output: u32,
  },
  Windows,
  Workspaces,
  Layers,
  SessionProtection,
  StopWhenUnlocked,
  SetDisplayPower {
    power: RequestedPower,
  },
  SwitchWorkspace {
    workspace: ControlWorkspace,
  },
  PreviousWorkspace,
  ToggleSpecialWorkspace {
    #[serde(default)]
    name: RequestedSpecial,
  },
  MoveWindowToWorkspace {
    id: Option<u64>,
    workspace: ControlWorkspace,
    #[serde(default)]
    visit: RequestedVisit,
  },
  FocusWindow {
    id: u64,
  },
  FocusDirection {
    direction: RequestedDirection,
  },
  SwapDirection {
    direction: RequestedDirection,
  },
  CloseWindow {
    id: Option<u64>,
  },
  ToggleFullscreen {
    id: Option<u64>,
  },
  ToggleFloating {
    id: Option<u64>,
  },
  SetFloatingGeometry {
    id: Option<u64>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
  },
  SetBindings {
    bindings: Vec<RequestedBinding>,
  },
  ReloadConfiguration,
  RunScript {
    name: String,
  },
  ToggleSplit,
  SetSplitRatio {
    ratio: f32,
  },
  SetWindowMode {
    id: u64,
    mode: RequestedMode,
  },
  Stop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestedOutputConfiguration {
  mode: AvailableMode,
  x: i32,
  y: i32,
  scale_percent: u16,
  transform: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestedMode {
  Tiled,
  Fullscreen,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestedPower {
  On,
  Off,
}

impl From<RequestedPower> for Power {
  fn from(requested: RequestedPower) -> Self {
    match requested {
      RequestedPower::On => Self::On,
      RequestedPower::Off => Self::Off,
    }
  }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ProtectionSnapshot {
  Unlocked,
  Securing,
  Locked,
}

impl From<Protection> for ProtectionSnapshot {
  fn from(state: Protection) -> Self {
    match state {
      Protection::Unlocked => Self::Unlocked,
      Protection::Securing => Self::Securing,
      Protection::Locked => Self::Locked,
    }
  }
}

#[derive(Serialize)]
struct EnvelopeReply<'desktop> {
  version: u16,
  reply: Reply<'desktop>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply<'desktop> {
  Outputs {
    outputs: Vec<OutputSnapshot>,
  },
  OutputConfigurations {
    outputs: Vec<OutputConfigurationSnapshot>,
  },
  OutputConfigurationRejected {
    message: &'static str,
  },
  Windows {
    windows: Vec<WindowSnapshot<'desktop>>,
  },
  Workspaces {
    workspaces: Vec<WorkspaceSnapshot>,
  },
  Layers {
    layers: Vec<LayerSnapshot>,
  },
  SessionProtection {
    state: ProtectionSnapshot,
  },
  DisplayPowerUnsupported,
  DisplayPowerFailed {
    message: String,
  },
  Applied,
  InvalidRequest,
  UnsupportedVersion,
  InvalidRatio,
  UnknownWindow,
  UnknownOutput,
  NoFocusedWindow,
  InvalidBinding,
  ConfigurationFailed {
    message: String,
  },
  UnknownScript,
  InvalidGeometry,
  FloatingWindow,
  InvalidWorkspaceOffset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
  Continue,
  Stop,
}

pub struct Control<Files: FileSystem> {
  socket: UnixDatagram,
  _path: BoundPath<Files>,
}

impl<Files: FileSystem + Reader> Control<Files> {
  #[must_use]
  pub fn bind<Dependency: Datagrams>(
    path: PathBuf,
    files: Files,
  ) -> core::result::Result<impl Effect<Self, io::Error, Dependency>, console_core_never::Never>
  {
    Ok(move |datagrams: &mut Dependency| Self::bind_with(path, files, datagrams))
  }

  fn bind_with(path: PathBuf, files: Files, datagrams: &mut impl Datagrams) -> io::Result<Self> {
    let socket = unix_datagram::bind(&path).run(datagrams)?;
    let Ok(bound) = BoundPath::new(path, files);
    let control = Self {
      socket,
      _path: bound,
    };
    run_shared(unix_datagram::nonblocking(), &control.socket)?;

    Ok(control)
  }

  #[must_use]
  pub fn dispatch<'service, Backend>(
    desktop: &mut Desktop,
    configuration: &mut Configuration,
    files: &mut Files,
    power: fn(&mut Backend, &mut Desktop, Power) -> io::Result<()>,
  ) -> Result<impl Effect<Command, io::Error, (&'service mut Self, &'service mut Backend)>, Never>
  {
    Ok(
      move |(control, backend): &mut (&'service mut Self, &'service mut Backend)| {
        control.next(desktop, configuration, files, &mut **backend, power)
      },
    )
  }

  fn next<Backend>(
    &self,
    desktop: &mut Desktop,
    configuration: &mut Configuration,
    files: &mut Files,
    backend: &mut Backend,
    power: fn(&mut Backend, &mut Desktop, Power) -> io::Result<()>,
  ) -> io::Result<Command> {
    let mut packet = [0; 4096];
    let received = run_shared(unix_datagram::receive_from(&mut packet), &self.socket).map(
      |(bytes, sender)| {
        let Ok(length) = fixed_index(bytes);

        (length, sender)
      },
    );
    let (length, sender) = match received {
      Ok(incoming) => incoming,
      Err(fault) => {
        return match fault.kind().cmp(&io::ErrorKind::WouldBlock) {
          std::cmp::Ordering::Equal => Ok(Command::Continue),
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
        };
      }
    };
    let Ok(end) = index(length);
    let request = packet.get(..end).filter(|bytes| bytes.len() < packet.len());
    let (reply, command) = match request {
      Some(bytes) => {
        let Ok(answered) = answer(desktop, configuration, files, bytes, backend, power);

        answered
      }
      None => (Reply::InvalidRequest, Command::Continue),
    };
    let Ok(()) = self.reply(reply, &sender);

    Ok(command)
  }

  fn reply(&self, reply: Reply<'_>, sender: &SocketAddr) -> Result<(), Never> {
    let bytes = match serde_json::to_vec(&EnvelopeReply {
      version: VERSION,
      reply,
    }) {
      Ok(encoded) => encoded,
      Err(fault) => {
        console_core_logging::warn!("compositor: could not encode control reply: {fault}");
        return Ok(());
      }
    };

    match run_shared(unix_datagram::send_to_address(&bytes, sender), &self.socket) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("compositor: could not send control reply: {fault}")
      }
    }

    Ok(())
  }
}

impl<Files: FileSystem> AsFd for Control<Files> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket.as_fd()
  }
}

fn answer<'desktop, Backend>(
  desktop: &'desktop mut Desktop,
  configuration: &mut Configuration,
  files: &mut (impl Reader + FileSystem),
  bytes: &[u8],
  backend: &mut Backend,
  power: fn(&mut Backend, &mut Desktop, Power) -> io::Result<()>,
) -> Result<(Reply<'desktop>, Command), Never> {
  let action = match serde_json::from_slice::<Envelope>(bytes) {
    Ok(Envelope {
      version: VERSION,
      request,
    }) => request,
    Ok(Envelope { .. }) => return Ok((Reply::UnsupportedVersion, Command::Continue)),
    Err(fault) => {
      console_core_logging::debug!("compositor: invalid control datagram: {fault}");
      return Ok((Reply::InvalidRequest, Command::Continue));
    }
  };

  Ok(match action {
    Action::Outputs => {
      let Ok(outputs) = desktop.output_snapshots();
      (Reply::Outputs { outputs }, Command::Continue)
    }
    Action::OutputConfigurations => {
      let Ok(outputs) = desktop.output_configurations();
      (Reply::OutputConfigurations { outputs }, Command::Continue)
    }
    Action::ConfigureOutput {
      output,
      connector,
      settings,
    } => {
      let Ok(reply) = configure_output(desktop, OutputId(output), &connector, settings);
      (reply, Command::Continue)
    }
    Action::FocusOutput { output } => {
      let Ok(reply) = command(desktop, DesktopAction::FocusOutput(OutputId(output)));
      reply
    }
    Action::Windows => {
      let Ok(windows) = desktop.snapshots();

      (Reply::Windows { windows }, Command::Continue)
    }
    Action::Workspaces => {
      let Ok(workspaces) = desktop.workspace_snapshots();

      (Reply::Workspaces { workspaces }, Command::Continue)
    }
    Action::Layers => {
      let Ok(layers) = desktop.layer_snapshots();

      (Reply::Layers { layers }, Command::Continue)
    }
    Action::SessionProtection => {
      let Ok(state) = desktop.session_protection();
      (
        Reply::SessionProtection {
          state: <crate::control::ProtectionSnapshot as ::core::convert::From<
            ::console_compositor_core::session::Protection,
          >>::from(state),
        },
        Command::Continue,
      )
    }
    Action::SetDisplayPower { power: requested } => {
      let desired_power = Power::from(requested);
      let reply = match power(backend, desktop, desired_power) {
        Ok(()) => Reply::Applied,
        Err(fault) => match fault.kind().cmp(&io::ErrorKind::Unsupported) {
          std::cmp::Ordering::Equal => Reply::DisplayPowerUnsupported,
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Reply::DisplayPowerFailed {
            message: fault.to_string(),
          },
        },
      };

      (reply, Command::Continue)
    }
    Action::SwitchWorkspace { workspace } => {
      let Ok(active) = desktop.active_workspace();
      let destination = match workspace.resolve(active) {
        Ok(destination) => destination,
        Err(_offset) => return Ok((Reply::InvalidWorkspaceOffset, Command::Continue)),
      };
      let Ok(switched) = command(desktop, DesktopAction::Switch(destination));

      switched
    }
    Action::PreviousWorkspace => {
      let Ok(explicit_value) = command(desktop, DesktopAction::Previous);
      explicit_value
    }
    Action::ToggleSpecialWorkspace { name } => {
      let action_2 = DesktopAction::ToggleSpecial(SpecialWorkspace::from(name));
      let Ok(toggled) = command(desktop, action_2);

      toggled
    }
    Action::MoveWindowToWorkspace {
      id,
      workspace,
      visit,
    } => {
      let Ok(active) = desktop.active_workspace();
      let destination = match workspace.resolve(active) {
        Ok(destination) => destination,
        Err(_offset) => return Ok((Reply::InvalidWorkspaceOffset, Command::Continue)),
      };
      let target = match id {
        Some(window) => Target::Window(window),
        None => Target::Focused,
      };

      {
        let Ok(explicit_value) = command(
          desktop,
          DesktopAction::Move {
            target,
            workspace: destination,
            visit: Visit::from(visit),
          },
        );
        explicit_value
      }
    }
    Action::FocusWindow { id } => {
      let Ok(explicit_value) = command(desktop, DesktopAction::Focus(id));
      explicit_value
    }
    Action::FocusDirection { direction } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Navigate {
          direction: Direction::from(direction),
          operation: Navigation::Focus,
        },
      );
      explicit_value
    }
    Action::SwapDirection { direction } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Navigate {
          direction: Direction::from(direction),
          operation: Navigation::Swap,
        },
      );
      explicit_value
    }
    Action::CloseWindow { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Close({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    Action::ToggleFullscreen { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::ToggleFullscreen({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    Action::ToggleFloating { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::ToggleFloating({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    Action::SetFloatingGeometry {
      id,
      x,
      y,
      width,
      height,
    } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::PlaceFloating {
          target: ({
            let Ok(explicit_value) = target(id);
            explicit_value
          }),
          area: Rectangle {
            origin: Point { x, y },
            size: Size { width, height },
          },
        },
      );
      explicit_value
    }
    Action::SetBindings { bindings } => {
      let Ok(scripts) = configuration.scripts();
      let reply = match parsed_bindings(bindings, scripts) {
        Ok(next) => {
          let Ok(()) = desktop.replace_bindings(next);
          Reply::Applied
        }
        Err(fault) => {
          console_core_logging::debug!("compositor: invalid binding: {fault}");
          Reply::InvalidBinding
        }
      };
      (reply, Command::Continue)
    }
    Action::ReloadConfiguration => {
      let reply = match configuration.reload(desktop, files) {
        Ok(()) => Reply::Applied,
        Err(fault) => Reply::ConfigurationFailed {
          message: fault.to_string(),
        },
      };

      (reply, Command::Continue)
    }
    Action::RunScript { name } => {
      let Ok(scripts) = configuration.scripts();
      let Ok(script) = scripts.named(&name);
      let reply = match script {
        Some(found) => {
          let Ok(()) = desktop.queue_script(found);

          Reply::Applied
        }
        None => Reply::UnknownScript,
      };

      (reply, Command::Continue)
    }
    Action::ToggleSplit => {
      let Ok(()) = desktop.toggle_split();

      (Reply::Applied, Command::Continue)
    }
    Action::SetSplitRatio { ratio } => match FiniteF32::of(ratio) {
      Ok(Some(value)) => {
        let Ok(()) = desktop.resize_split(value);

        (Reply::Applied, Command::Continue)
      }
      Ok(None) => (Reply::InvalidRatio, Command::Continue),
    },
    Action::SetWindowMode { id, mode } => {
      let requested = match mode {
        RequestedMode::Tiled => WindowMode::Tiled,
        RequestedMode::Fullscreen => WindowMode::Fullscreen,
      };
      let reply = match desktop.window_mode(id, requested) {
        Ok(()) => Reply::Applied,
        Err(Rejected::UnknownWindow) => Reply::UnknownWindow,
        Err(
          fault @ (Rejected::SurfaceLimit
          | Rejected::UnknownSurface
          | Rejected::Role
          | Rejected::Constructed
          | Rejected::Parent
          | Rejected::Sibling
          | Rejected::CallbackLimit),
        ) => {
          console_core_logging::debug!("compositor: could not set window mode: {fault:?}");
          Reply::UnknownWindow
        }
      };

      (reply, Command::Continue)
    }
    Action::Stop => (Reply::Applied, Command::Stop),
    Action::StopWhenUnlocked => {
      let Ok(state) = desktop.session_protection();

      match state {
        Protection::Unlocked => (Reply::Applied, Command::Stop),
        Protection::Securing | Protection::Locked => (
          Reply::SessionProtection { state: ProtectionSnapshot::from(state) },
          Command::Continue,
        ),
      }
    }
  })
}

fn configure_output<'desktop>(
  desktop: &mut Desktop,
  output: OutputId,
  connector: &str,
  settings: RequestedOutputConfiguration,
) -> Result<Reply<'desktop>, Never> {
  let scale = match DisplayScale::from_percent(settings.scale_percent) {
    Ok(scale) => scale,
    Err(InvalidScale::Zero) => {
      return Ok(Reply::OutputConfigurationRejected {
        message: "display scale must be positive",
      });
    }
  };
  let transform = match Transform::of(settings.transform) {
    Ok(transform) => transform,
    Err(ParseError::Flipped(_) | ParseError::Unknown(_)) => {
      return Ok(Reply::OutputConfigurationRejected {
        message: "unsupported display rotation",
      });
    }
  };
  let change = OutputChange {
    output,
    connector,
    mode: settings.mode,
    position: Point {
      x: settings.x,
      y: settings.y,
    },
    scale,
    transform,
  };

  let message = match desktop.configure_output(change) {
    Ok(()) => return Ok(Reply::Applied),
    Err(OutputChangeError::UnknownOutput) => return Ok(Reply::UnknownOutput),
    Err(OutputChangeError::Locked) => {
      "display settings are locked while the session is protected"
    }
    Err(OutputChangeError::UnavailableMode) => "this display does not advertise that mode",
    Err(OutputChangeError::InvalidPosition) => {
      "the display position overlaps another output or exceeds the desktop bounds"
    }
  };

  Ok(Reply::OutputConfigurationRejected { message })
}

#[must_use]
fn target(id: Option<u64>) -> core::result::Result<Target, console_core_never::Never> {
  Ok(match id {
    Some(window) => Target::Window(window),
    None => Target::Focused,
  })
}

fn command(
  desktop: &mut Desktop,
  action: DesktopAction,
) -> core::result::Result<(Reply<'static>, Command), console_core_never::Never> {
  let reply = match desktop.act(action) {
    Ok(()) => Reply::Applied,
    Err(ActionError::UnknownWindow) => Reply::UnknownWindow,
    Err(ActionError::UnknownOutput) => Reply::UnknownOutput,
    Err(ActionError::NoFocusedWindow) => Reply::NoFocusedWindow,
    Err(ActionError::InvalidGeometry) => Reply::InvalidGeometry,
    Err(ActionError::FloatingWindow) => Reply::FloatingWindow,
  };

  Ok((reply, Command::Continue))
}
