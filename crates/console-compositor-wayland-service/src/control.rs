//! The scripting boundary is a versioned JSON request/reply API over a Unix
//! datagram socket. A sender binds its own address to receive its reply.

use crate::configuration::Configuration;
use crate::host::BoundPath;
use console_compositor_configuration::{DesktopAction, Navigation, ScriptId, Target, parsed_bindings};
use console_compositor_core::WindowMode;
use console_compositor_core::output::{DisplayScale, InvalidScale, OutputId, Power};
use console_compositor_core::session::GuardedStop;
use console_compositor_layout::workspaces::{Direction, Visit};
use console_compositor_wayland_desktop::controller::Controller;
use console_compositor_wayland_desktop::desktop::output::{
  OutputChange, OutputChangeError, OutputConfigurationSnapshot, OutputSnapshot,
};
use console_compositor_wayland_desktop::desktop::{
  ActionError, Desktop, LayerSnapshot, Rejected, WindowSnapshot, WorkspaceSnapshot,
};
use console_compositor_wayland_native::Command;
use console_core_finite_numbers::FiniteF32;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_screen_orientation::{ParseError, Transform};
use console_operating_system::unix_datagram::{self, Datagrams};
use console_operating_system::{Effect, run_shared};
use console_operating_system_atomic_writes::{Reader, filesystem::FileSystem};
use serde::Serialize;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};

pub use console_compositor_commands::CONTROL_ENV;

#[must_use]
pub fn path(display: &Path) -> Result<PathBuf, Never> {
  let mut path = display.as_os_str().to_os_string();
  path.push(".control");

  Ok(PathBuf::from(path))
}

use console_compositor_commands::{
  Envelope, OutputRequest, ProtectionSnapshot, REQUEST_BYTES, RequestedMode, Shortcut, VERSION,
};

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
  Shell {
    windows: Vec<console_compositor_wayland_desktop::desktop::ShellWindow<'desktop>>,
    focused: Option<u64>,
    workspaces: Vec<WorkspaceSnapshot>,
    outputs: Vec<OutputConfigurationSnapshot>,
    layers: Vec<LayerSnapshot>,
    shortcuts: &'desktop [Shortcut],
    keyboard: Option<(&'desktop [String], u32)>,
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
  NotPinnable,
  InvalidWorkspaceOffset,
}

pub struct Control<Files: FileSystem> {
  socket: UnixDatagram,
  _path: BoundPath<Files>,
  packet: Vec<u8>,
}

impl<Files: FileSystem + Reader> Control<Files> {
  #[must_use = "this effect does nothing until it is run"]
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
      packet: (0..REQUEST_BYTES).map(|_| 0).collect(),
    };
    run_shared(unix_datagram::nonblocking(), &control.socket)?;

    Ok(control)
  }

  #[must_use = "this effect does nothing until it is run"]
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
    &mut self,
    desktop: &mut Desktop,
    configuration: &mut Configuration,
    files: &mut Files,
    backend: &mut Backend,
    power: fn(&mut Backend, &mut Desktop, Power) -> io::Result<()>,
  ) -> io::Result<Command> {
    let packet = &mut self.packet;
    let received = run_shared(unix_datagram::receive_from(packet), &self.socket);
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
    let request = packet
      .get(..end)
      .reject(|bytes| bytes.len() >= packet.len());
    let (reply, command) = match request {
      Some(bytes) => {
        let Ok(answered) = answer(
          desktop,
          configuration,
          files,
          bytes,
          backend,
          power,
          &sender,
        );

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
  sender: &SocketAddr,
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
    console_compositor_commands::Command::PlaceLaunch { pid, placement } => {
      let reply = match desktop.launched(pid, placement) {
        Ok(()) => Reply::Applied,
        Err(message) => {
          console_core_logging::warn!("could not place launch: {message}");
          Reply::InvalidRequest
        }
      };
      (reply, Command::Continue)
    }
    console_compositor_commands::Command::Outputs => {
      let Ok(outputs) = desktop.output_snapshots();
      (Reply::Outputs { outputs }, Command::Continue)
    }
    console_compositor_commands::Command::OutputConfigurations => {
      let Ok(outputs) = desktop.output_configurations();
      (Reply::OutputConfigurations { outputs }, Command::Continue)
    }
    console_compositor_commands::Command::ConfigureOutput {
      output,
      connector,
      settings,
    } => {
      let request = OutputRequest {
        output,
        connector,
        settings,
      };
      let Ok(reply) = configure_outputs(desktop, &[request]);
      (reply, Command::Continue)
    }
    console_compositor_commands::Command::ConfigureOutputs { outputs } => {
      let Ok(reply) = configure_outputs(desktop, &outputs);
      (reply, Command::Continue)
    }
    console_compositor_commands::Command::FocusOutput { output } => {
      let Ok(reply) = command(desktop, DesktopAction::FocusOutput(OutputId(output)));
      reply
    }
    console_compositor_commands::Command::SetColorGains { gains } => {
      match desktop.set_color_gains(gains) {
        Ok(()) => (Reply::Applied, Command::Continue),
        Err(()) => (Reply::InvalidRequest, Command::Continue),
      }
    }
    console_compositor_commands::Command::PasteInto { id } => {
      let Ok(result) = answer_for_paste_into(desktop, id);
      (result, Command::Continue)
    }
    console_compositor_commands::Command::SetLayouts { layouts } => {
      let Ok(reply) = change_keyboard_layout(desktop, Some(layouts), 0);

      (reply, Command::Continue)
    }
    console_compositor_commands::Command::SwitchLayout { index: selected } => {
      let Ok(reply) = change_keyboard_layout(desktop, None, selected);

      (reply, Command::Continue)
    }
    console_compositor_commands::Command::RegisterShortcuts { shortcuts } => {
      match Controller::register(shortcuts, sender.clone()) {
        Ok(controller) => {
          let Ok(()) = desktop.replace_controller(controller);
          (Reply::Applied, Command::Continue)
        }
        Err(()) => (Reply::InvalidBinding, Command::Continue),
      }
    }
    console_compositor_commands::Command::Shell => {
      let Ok(windows) = desktop.shell_windows();
      let Ok(focused) = desktop.focused_window();
      let Ok(workspaces) = desktop.workspace_snapshots();
      let Ok(outputs) = desktop.output_configurations();
      let Ok(layers) = desktop.layer_snapshots();
      let Ok(shortcuts) = desktop.shortcuts();
      let Ok(seat) = desktop.seat();
      (
        Reply::Shell {
          windows,
          focused,
          workspaces,
          outputs,
          layers,
          shortcuts,
          keyboard: seat.map(|seat| (seat.layouts.as_slice(), seat.active_layout)),
        },
        Command::Continue,
      )
    }
    console_compositor_commands::Command::Windows => {
      let Ok(windows) = desktop.snapshots();

      (Reply::Windows { windows }, Command::Continue)
    }
    console_compositor_commands::Command::Workspaces => {
      let Ok(workspaces) = desktop.workspace_snapshots();

      (Reply::Workspaces { workspaces }, Command::Continue)
    }
    console_compositor_commands::Command::Layers => {
      let Ok(layers) = desktop.layer_snapshots();

      (Reply::Layers { layers }, Command::Continue)
    }
    console_compositor_commands::Command::SessionProtection => {
      let Ok(state) = desktop.session_protection();
      (
        Reply::SessionProtection {
          state: ProtectionSnapshot::from(state),
        },
        Command::Continue,
      )
    }
    console_compositor_commands::Command::SetDisplayPower { power: requested } => {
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
    console_compositor_commands::Command::SwitchWorkspace { workspace } => {
      let Ok(active) = desktop.active_workspace();
      let destination = match workspace.resolve(active) {
        Ok(destination) => destination,
        Err(_offset) => return Ok((Reply::InvalidWorkspaceOffset, Command::Continue)),
      };
      let Ok(switched) = command(desktop, DesktopAction::Switch(destination));

      switched
    }
    console_compositor_commands::Command::PreviousWorkspace => {
      let Ok(explicit_value) = command(desktop, DesktopAction::Previous);
      explicit_value
    }
    console_compositor_commands::Command::ToggleSpecialWorkspace(workspace) => {
      let action_2 = DesktopAction::ToggleSpecial(workspace.name);
      let Ok(toggled) = command(desktop, action_2);

      toggled
    }
    console_compositor_commands::Command::MoveWindowToWorkspace {
      id,
      workspace,
      visit,
    } => {
      let Ok(active) = desktop.active_workspace();
      let destination = match workspace.resolve(active) {
        Ok(destination) => destination,
        Err(_offset) => return Ok((Reply::InvalidWorkspaceOffset, Command::Continue)),
      };
      let Ok(target) = answer_for_move_window_to_workspace(id);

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
    console_compositor_commands::Command::FocusWindow { id } => {
      let Ok(explicit_value) = command(desktop, DesktopAction::Focus(id));
      explicit_value
    }
    console_compositor_commands::Command::FocusDirection { direction } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Navigate {
          direction: Direction::from(direction),
          operation: Navigation::Focus,
        },
      );
      explicit_value
    }
    console_compositor_commands::Command::SwapDirection { direction } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Navigate {
          direction: Direction::from(direction),
          operation: Navigation::Swap,
        },
      );
      explicit_value
    }
    console_compositor_commands::Command::Preselect { side } => {
      let Ok(reply) = command(desktop, DesktopAction::Preselect(side.map(Direction::from)));
      reply
    }
    console_compositor_commands::Command::TogglePinned { id } => {
      let Ok(target) = target(id);
      let Ok(reply) = command(desktop, DesktopAction::TogglePinned(target));
      reply
    }
    console_compositor_commands::Command::PlaceBeside { id, anchor, side } => {
      let Ok(reply) = command(
        desktop,
        DesktopAction::Beside {
          window: id,
          anchor,
          side: Direction::from(side),
        },
      );
      reply
    }
    console_compositor_commands::Command::MoveToRoot => {
      let Ok(reply) = command(desktop, DesktopAction::ToRoot);
      reply
    }
    console_compositor_commands::Command::WorkspaceToOutput { workspace, output } => {
      let Ok(active) = desktop.active_workspace();
      let destination = match workspace.resolve(active) {
        Ok(destination) => destination,
        Err(_invalid_offset) => return Ok((Reply::InvalidWorkspaceOffset, Command::Continue)),
      };
      let Ok(reply) = command(
        desktop,
        DesktopAction::ToOutput {
          workspace: destination,
          output: OutputId(output),
        },
      );
      reply
    }
    console_compositor_commands::Command::DisconnectWindow { id } => {
      let Ok(reply) = command(desktop, DesktopAction::Disconnect(id));
      reply
    }
    console_compositor_commands::Command::ResizeWindow { id, x, y } => {
      let Ok(target) = target(id);
      let Ok(reply) = command(desktop, DesktopAction::Resize { target, x, y });
      reply
    }
    console_compositor_commands::Command::ResizeAligned { direction } => {
      let Ok(reply) = command(desktop, DesktopAction::ResizeAligned(direction));
      reply
    }
    console_compositor_commands::Command::SwapSplit => {
      let Ok(()) = desktop.swap_split();
      (Reply::Applied, Command::Continue)
    }
    console_compositor_commands::Command::CloseWindow { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::Close({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    console_compositor_commands::Command::ToggleFullscreen { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::ToggleFullscreen({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    console_compositor_commands::Command::ToggleFloating { id } => {
      let Ok(explicit_value) = command(
        desktop,
        DesktopAction::ToggleFloating({
          let Ok(explicit_value) = target(id);
          explicit_value
        }),
      );
      explicit_value
    }
    console_compositor_commands::Command::SetFloatingGeometry {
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
    console_compositor_commands::Command::SetBindings { bindings } => {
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
    console_compositor_commands::Command::ReloadConfiguration => {
      let reply = match configuration.reload(desktop, files) {
        Ok(()) => Reply::Applied,
        Err(fault) => Reply::ConfigurationFailed {
          message: fault.to_string(),
        },
      };

      (reply, Command::Continue)
    }
    console_compositor_commands::Command::RunScript { name } => {
      let Ok(scripts) = configuration.scripts();
      let Ok(script) = scripts.named(&name);
      let Ok(reply) = answer_for_run_script(desktop, script);

      (reply, Command::Continue)
    }
    console_compositor_commands::Command::ToggleSplit => {
      let Ok(()) = desktop.toggle_split();

      (Reply::Applied, Command::Continue)
    }
    console_compositor_commands::Command::SetSplitRatio { ratio } => match FiniteF32::of(ratio) {
      Ok(Some(value)) => {
        let Ok(()) = desktop.resize_split(value);

        (Reply::Applied, Command::Continue)
      }
      Ok(None) => (Reply::InvalidRatio, Command::Continue),
    },
    console_compositor_commands::Command::SetWindowMode { id, mode } => {
      let requested = match mode {
        RequestedMode::Tiled => WindowMode::Tiled,
        RequestedMode::Fullscreen => WindowMode::Fullscreen,
      };
      let Ok(reply) = answer_for_set_window_mode(desktop, id, requested);

      (reply, Command::Continue)
    }
    console_compositor_commands::Command::Stop => (Reply::Applied, Command::Stop),
    console_compositor_commands::Command::StopWhenUnlocked => {
      let Ok(state) = desktop.session_protection();

      let Ok(decision) = state.guarded_stop();

      match decision {
        GuardedStop::Accepted => (Reply::Applied, Command::Stop),
        GuardedStop::RefusedWhileSecuring | GuardedStop::RefusedWhileLocked => (
          Reply::SessionProtection {
            state: ProtectionSnapshot::from(state),
          },
          Command::Continue,
        ),
      }
    }
  })
}

fn answer_for_paste_into<'desktop>(
  desktop: &'desktop mut Desktop,
  id: u64,
) -> Result<Reply<'desktop>, Never> {
  Ok(match desktop.paste_into(id) {
    Ok(()) => Reply::Applied,
    Err(()) => Reply::NoFocusedWindow,
  })
}

fn answer_for_move_window_to_workspace(id: Option<u64>) -> Result<Target, Never> {
  Ok(match id {
    Some(window) => Target::Window(window),
    None => Target::Focused,
  })
}

fn answer_for_run_script<'desktop>(
  desktop: &'desktop mut Desktop,
  script: Option<ScriptId>,
) -> Result<Reply<'desktop>, Never> {
  Ok(match script {
    Some(found) => {
      let Ok(()) = desktop.queue_script(found);

      Reply::Applied
    }
    None => Reply::UnknownScript,
  })
}

fn answer_for_set_window_mode<'desktop>(
  desktop: &'desktop mut Desktop,
  id: u64,
  requested: WindowMode,
) -> Result<Reply<'desktop>, Never> {
  Ok(match desktop.window_mode(id, requested) {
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
  })
}

fn change_keyboard_layout(
  desktop: &mut Desktop,
  replacement: Option<Vec<String>>,
  selected: u32,
) -> Result<Reply<'static>, Never> {
  Ok(
    match desktop.change_keyboard_layout(replacement, selected) {
      Ok(Some(())) => Reply::Applied,
      Ok(None) => Reply::InvalidRequest,
      Err(fault) => {
        console_core_logging::warn!("compositor: changing keyboard layout: {fault}");
        Reply::InvalidRequest
      }
    },
  )
}

fn output_change(request: &OutputRequest) -> Result<OutputChange<'_>, Reply<'static>> {
  let settings = &request.settings;
  let scale =
    DisplayScale::from_percent(settings.scale_percent).map_err(|InvalidScale::Zero| {
      Reply::OutputConfigurationRejected {
        message: "display scale must be positive",
      }
    })?;
  let transform = Transform::of(settings.transform).map_err(|fault| match fault {
    ParseError::Flipped(_) | ParseError::Unknown(_) => Reply::OutputConfigurationRejected {
      message: "unsupported display rotation",
    },
  })?;
  Ok(OutputChange {
    output: OutputId(request.output),
    connector: &request.connector,
    mode: settings.mode,
    position: Point {
      x: settings.x,
      y: settings.y,
    },
    scale,
    transform,
  })
}

fn configure_outputs(
  desktop: &mut Desktop,
  requests: &[OutputRequest],
) -> Result<Reply<'static>, Never> {
  match requests {
    [] => return Ok(Reply::InvalidRequest),
    [_, ..] => {}
  }

  let parsed = requests
    .iter()
    .map(output_change)
    .collect::<Result<Vec<_>, _>>();
  let changes = match parsed {
    Ok(changes) => changes,
    Err(refusal) => return Ok(refusal),
  };
  let outcome = desktop.configure_outputs(&changes);
  output_reply(outcome)
}

fn output_reply(outcome: Result<(), OutputChangeError>) -> Result<Reply<'static>, Never> {
  let message = match outcome {
    Ok(()) => return Ok(Reply::Applied),
    Err(OutputChangeError::DuplicateOutput) => "display listed more than once",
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
    Err(ActionError::NotPinnable) => Reply::NotPinnable,
  };

  Ok((reply, Command::Continue))
}

impl<Files: FileSystem> Control<Files> {
  pub fn deliver_shortcuts(&self, desktop: &mut Desktop) -> Result<(), Never> {
    let (endpoint, pending) = match desktop.shortcut_delivery() {
      Ok(Some(delivery)) => delivery,
      Ok(None) => return Ok(()),
    };
    let mut lost = None;

    for index in pending {
      let bytes = index.to_le_bytes();

      match run_shared(
        unix_datagram::send_to_address(&bytes, endpoint),
        &self.socket,
      ) {
        Ok(()) => {}
        Err(why) => {
          console_core_logging::warn!("sending keyboard shortcut to controller: {why}");
          lost = (why.kind() != io::ErrorKind::WouldBlock).then(Controller::default);
          break;
        }
      }
    }

    Self::deliver_shortcuts_with_lost(desktop, lost)
  }

  fn deliver_shortcuts_with_lost(
    desktop: &mut Desktop,
    lost: Option<Controller>,
  ) -> Result<(), Never> {
    match lost {
      Some(replacement) => desktop.replace_controller(replacement),
      None => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor_commands::OutputConfiguration;
  use console_compositor_wayland_desktop::desktop::OUTPUT;
  use console_core_display_modes::AvailableMode;

  fn monitor(output: u32, x: i32) -> OutputRequest {
    OutputRequest {
      output,
      connector: format!("CONSOLE-{output}"),
      settings: OutputConfiguration {
        mode: AvailableMode {
          width: OUTPUT.size.width,
          height: OUTPUT.size.height,
          refresh_millihertz: OUTPUT.refresh_millihertz,
        },
        x,
        y: 0,
        scale_percent: 100,
        transform: 0,
      },
    }
  }

  #[test]
  fn a_layout_keeps_matching_positions_when_scaling_the_first_display() -> io::Result<()> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(specs) = desktop.virtual_specs(&[OUTPUT.size]);
    desktop.set_outputs(&specs)?;
    let layout = |scene: &Desktop| {
      let Ok(displays) = scene.displays();
      displays
        .map(|display| (display.origin.x, display.geometry.logical.width))
        .collect::<Vec<_>>()
    };
    assert_eq!(layout(&desktop), [(0, 800), (800, 800)]);
    let mut first = monitor(1, 0);
    first.settings.scale_percent = 200;
    let Ok(edited) = configure_outputs(&mut desktop, std::slice::from_ref(&first));
    assert!(matches!(edited, Reply::Applied));
    assert_eq!(layout(&desktop), [(0, 400), (400, 800)]);
    let Ok(reset) = configure_outputs(&mut desktop, &[monitor(1, 0)]);
    assert!(matches!(reset, Reply::Applied));
    assert_eq!(layout(&desktop), [(0, 800), (800, 800)]);

    let Ok(reply) = configure_outputs(&mut desktop, &[first, monitor(2, 800)]);
    assert!(matches!(reply, Reply::Applied));
    assert_eq!(layout(&desktop), [(0, 400), (800, 800)]);
    Ok(())
  }

  #[test]
  fn native_layout_checks_the_final_positions_before_committing() -> io::Result<()> {
    let Ok(mut desktop) = Desktop::new(OUTPUT);
    let Ok(specs) = desktop.virtual_specs(&[OUTPUT.size]);
    desktop.set_outputs(&specs)?;
    let positions = |scene: &Desktop| {
      let Ok(displays) = scene.displays();
      displays.map(|display| display.origin.x).collect::<Vec<_>>()
    };
    let Ok(initial) = configure_outputs(&mut desktop, &[monitor(1, 100), monitor(2, 900)]);
    assert!(matches!(initial, Reply::Applied));
    let mut unavailable = monitor(2, 900);
    unavailable.settings.mode.width = 1;

    for invalid in [unavailable, monitor(2, 1800), monitor(1, 100)] {
      let Ok(reply) = configure_outputs(&mut desktop, &[monitor(1, 1800), invalid]);
      assert!(matches!(reply, Reply::OutputConfigurationRejected { .. }));
      assert_eq!(positions(&desktop), [100, 900]);
    }

    let Ok(swapped) = configure_outputs(&mut desktop, &[monitor(1, 900), monitor(2, 100)]);
    assert!(matches!(swapped, Reply::Applied));
    assert_eq!(positions(&desktop), [900, 100]);
    Ok(())
  }
}
