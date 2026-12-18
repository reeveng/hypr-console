//! Client for the Console session's control socket.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use console_compositor_core::output::Power;
pub use console_compositor_core::session::Protection;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index, whole_u16, whole_u32};
use console_core_time::Duration;
use console_operating_system_linux::run_shared;
use console_operating_system_linux::unix_datagram::{self, LocalDatagrams, Timeouts};
use console_operating_system_linux::unix_stream::{self, Connector};
use serde::de::IgnoredAny;
use serde::Deserialize;

use crate::setup::{Mode, Output, OutputFocus, OutputRule, OutputScale, RefreshHertz};
use crate::{
  Action, Carrying, RequestedDirection, Layer, Monitor, TileChange, Workspace, WorkspaceTarget,
};

mod actions;
mod launch;
pub(crate) use launch::start_with_rules;
mod shell;
pub(crate) use actions::{Step, result, run_steps, steps};
pub(crate) use shell::snapshot;
pub use shell::{Changes, Shell};

const PATIENCE: Duration = Duration::from_millis(250);
const SLOW_REQUEST_PATIENCE: Duration = Duration::from_secs(3);

pub fn control_path(display: &Path) -> Result<PathBuf, Never> {
  let mut path = display.as_os_str().to_os_string();
  path.push(".control");

  Ok(PathBuf::from(path))
}

#[derive(Debug)]
pub enum Error {
  Io(io::Error),
  Json(serde_json::Error),
  Unsupported,
  InvalidWorkspace,
  InvalidReply,
  InvalidOutputConfiguration,
  OutputConfigurationRejected(String),
  Rejected(&'static str),
}

impl std::fmt::Display for Error {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Io(fault) => fault.fmt(out),
      Self::Json(fault) => fault.fmt(out),
      Self::Unsupported => {
        out.write_str("the Console compositor does not support this operation")
      }
      Self::InvalidWorkspace => {
        out.write_str("workspace number must be a positive 32-bit integer")
      }
      Self::InvalidReply => out.write_str("unexpected reply from the Console compositor"),
      Self::InvalidOutputConfiguration => out.write_str("invalid display settings"),
      Self::OutputConfigurationRejected(message) => message.fmt(out),
      Self::Rejected(status) => write!(
        out,
        "the Console compositor rejected the request ({status})"
      ),
    }
  }
}

impl std::error::Error for Error {}

pub fn subscribe(control: &Path, sockets: &mut impl Connector) -> io::Result<UnixStream> {
  use console_operating_system_linux::Effect;

  let events = control.with_extension("events");

  unix_stream::connect_nonblocking(&events).run(sockets)
}

pub enum WorkspaceUpdate {
  Changed,
  Pending,
  Disconnected,
}

enum UpdateReadFailure {
  Retry,
  Failed,
}

impl From<bool> for UpdateReadFailure {
  fn from(retryable: bool) -> Self {
    match retryable {
      true => Self::Retry,
      false => Self::Failed,
    }
  }
}

pub fn read_update(stream: &UnixStream) -> io::Result<WorkspaceUpdate> {
  let mut buffer = [0; 4096];

  match run_shared(unix_stream::read_available(&mut buffer), stream) {
    Ok([]) => Ok(WorkspaceUpdate::Disconnected),
    Ok(events) => match events.iter().find(|&&version| version != 1) {
      None => Ok(WorkspaceUpdate::Changed),
      Some(_unsupported_version) => Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unknown compositor notification",
      )),
    },
    Err(fault) => match UpdateReadFailure::from(matches!(
      fault.kind(),
      io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )) {
      UpdateReadFailure::Retry => Ok(WorkspaceUpdate::Pending),
      UpdateReadFailure::Failed => Err(fault),
    },
  }
}

use console_compositor_commands::{
  Command, Envelope, OutputConfiguration, RequestedPower, RequestedVisit, VERSION,
};
use console_compositor_commands::workspace::{ControlWorkspace, ToggleSpecialWorkspace, parse_special};
use console_monitor::AvailableMode;
pub use console_compositor_commands::{CONTROL_ENV, LockBehavior, RepeatMode, Shortcut};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeReply<T> {
  version: u16,
  reply: T,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply {
  Workspaces {
    workspaces: Vec<WorkspaceEntry>,
  },
  #[serde(alias = "output_configurations")]
  Outputs {
    outputs: Vec<OutputEntry>,
  },
  OutputConfigurationRejected {
    message: String,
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
  InvalidBinding,
  InvalidGeometry,
  InvalidRatio,
  ConfigurationFailed {
    message: String,
  },
  UnsupportedVersion,
  UnknownScript,
  UnknownWindow,
  UnknownOutput,
  NoFocusedWindow,
  FloatingWindow,
  NotPinnable,
  InvalidWorkspaceOffset,
}

enum Answer {
  Workspaces(Vec<WorkspaceEntry>),
  Outputs(Vec<OutputEntry>),
  SessionProtection(Protection),
  Applied,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProtectionSnapshot {
  Unlocked,
  Securing,
  Locked,
}

impl From<ProtectionSnapshot> for Protection {
  fn from(state: ProtectionSnapshot) -> Self {
    match state {
      ProtectionSnapshot::Unlocked => Self::Unlocked,
      ProtectionSnapshot::Securing => Self::Securing,
      ProtectionSnapshot::Locked => Self::Locked,
    }
  }
}

pub fn session_protection(at: &Path) -> Result<Protection, Error> {
  let (answer, _text) = exchange(at, Command::SessionProtection)?;

  match answer {
    Answer::SessionProtection(state) => Ok(state),
    Answer::Workspaces(_) | Answer::Outputs(_) | Answer::Applied => Err(Error::InvalidReply),
  }
}

pub fn stop_when_unlocked(at: &Path) -> Result<Protection, Error> {
  let (answer, _text) = exchange(at, Command::StopWhenUnlocked)?;

  match answer {
    Answer::Applied => Ok(Protection::Unlocked),
    Answer::SessionProtection(state) => Ok(state),
    Answer::Workspaces(_) | Answer::Outputs(_) => Err(Error::InvalidReply),
  }
}

pub fn set_display_power(at: &Path, power: Power) -> Result<(), Error> {
  let requested = match power {
    Power::On => RequestedPower::On,
    Power::Off => RequestedPower::Off,
  };
  let (answer, _text) = exchange(at, Command::SetDisplayPower { power: requested })?;

  applied(answer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceEntry {
  id: WorkspaceKey,
  active: Selection,
  windows: u64,
  #[serde(rename = "visible")]
  _visible: Option<IgnoredAny>,
  #[serde(rename = "output")]
  display: Option<u32>,
  #[serde(rename = "focused")]
  _focused: Option<IgnoredAny>,
  #[serde(rename = "fullscreen")]
  filled: Option<u64>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(from = "bool")]
enum Selection {
  Active,
  Inactive,
}

impl From<bool> for Selection {
  fn from(active: bool) -> Self {
    match active {
      true => Self::Active,
      false => Self::Inactive,
    }
  }
}

#[derive(PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum WorkspaceKey {
  Number(std::num::NonZeroU32),
  Label(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the input rule checks serde before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "exchange caps the complete control datagram before decoding any output or mode list"
)]
struct OutputEntry {
  name: Box<str>,
  mode_width: u32,
  mode_height: u32,
  refresh_millihertz: u32,
  scale_percent: u16,
  transform: i64,
  #[serde(rename = "id")]
  identifier: Option<u32>,
  x: Option<i32>,
  y: Option<i32>,
  #[serde(rename = "width")]
  _width: Option<IgnoredAny>,
  #[serde(rename = "height")]
  _height: Option<IgnoredAny>,
  #[serde(rename = "pixel_width")]
  _pixel_width: Option<IgnoredAny>,
  #[serde(rename = "pixel_height")]
  _pixel_height: Option<IgnoredAny>,
  focused: Option<Selection>,
  #[serde(default)]
  available_modes: Vec<AvailableMode>,
}

#[derive(Deserialize, Hash, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct LayerEntry {
  namespace: Box<str>,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

#[doc = "Bound each reply at the datagram boundary before decoding any string or collection."]
#[doc = "Send a typed command and return the version-checked JSON reply."]
pub fn send(at: &Path, command: Command) -> Result<serde_json::Value, Error> {
  let (reply, _) = receive(at, command)?;
  Ok(reply)
}

fn exchange(at: &Path, request: Command) -> Result<(Answer, String), Error> {
  let (reply, text) = receive::<Reply>(at, request)?;
  let answer = reply.answer()?;
  Ok((answer, text))
}

fn receive<T: serde::de::DeserializeOwned>(
  at: &Path,
  request: Command,
) -> Result<(T, String), Error> {
  let (reply, text, _) = transaction(at, request)?;
  Ok((reply, text))
}

fn transaction<T: serde::de::DeserializeOwned>(
  at: &Path,
  request: Command,
) -> Result<(T, String, std::os::unix::net::UnixDatagram), Error> {
  let patience = match request {
    Command::PlaceLaunch { .. }
    | Command::Outputs
    | Command::Layers
    | Command::Windows
    | Command::SetWindowMode { .. }
    | Command::PreviousWorkspace
    | Command::RunScript { .. }
    | Command::SetBindings { .. }
    | Command::Stop
    | Command::Preselect { .. }
    | Command::TogglePinned { .. }
    | Command::PlaceBeside { .. }
    | Command::WorkspaceToOutput { .. }
    | Command::MoveToRoot
    | Command::ResizeWindow { .. }
    | Command::SwapSplit
    | Command::DisconnectWindow { .. }
    | Command::SetColorGains { .. }
    | Command::PasteInto { .. }
    | Command::RegisterShortcuts { .. } => PATIENCE,
    Command::Shell
    | Command::FocusWindow { .. }
    | Command::FocusOutput { .. }
    | Command::ToggleSpecialWorkspace(_)
    | Command::ToggleFloating { .. }
    | Command::SetFloatingGeometry { .. }
    | Command::SetSplitRatio { .. }
    | Command::ReloadConfiguration => PATIENCE,
    Command::SetLayouts { .. }
    | Command::SwitchLayout { .. }
    | Command::SetDisplayPower { .. } => SLOW_REQUEST_PATIENCE,
    Command::Workspaces
    | Command::OutputConfigurations
    | Command::ConfigureOutput { .. }
    | Command::SessionProtection
    | Command::StopWhenUnlocked
    | Command::SwitchWorkspace { .. }
    | Command::MoveWindowToWorkspace { .. }
    | Command::FocusDirection { .. }
    | Command::SwapDirection { .. }
    | Command::CloseWindow { .. }
    | Command::ToggleFullscreen { .. }
    | Command::ToggleSplit => PATIENCE,
  };
  let packet = serde_json::to_vec(&Envelope {
    version: VERSION,
    request,
  })
  .map_err(Error::Json)?;
  let socket = LocalDatagrams::run(unix_datagram::unnamed()).map_err(Error::Io)?;
  let limits = Timeouts {
    receive: patience,
    send: patience,
  };
  run_shared(unix_datagram::timeouts(limits), &socket).map_err(Error::Io)?;
  run_shared(unix_datagram::connect(at), &socket).map_err(Error::Io)?;
  run_shared(unix_datagram::send(&packet), &socket).map_err(Error::Io)?;
  let mut buffer = vec![0; const { 256 * 1024 }];
  let Ok(capacity) = fixed_index(buffer.len());
  let received = run_shared(unix_datagram::receive(&mut buffer), &socket)
    .map(fixed_index)
    .map_err(Error::Io)?;
  let Ok(received_bytes) = received;

  match received_bytes.cmp(&capacity) {
    std::cmp::Ordering::Less => {}
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => return Err(Error::InvalidReply),
  }

  let Ok(used) = index(received_bytes);
  buffer.truncate(used);
  let text = String::from_utf8(buffer).map_err(|_encoding| Error::InvalidReply)?;
  let envelope: EnvelopeReply<T> = serde_json::from_str(&text).map_err(Error::Json)?;

  match Equality::from(envelope.version == VERSION) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::InvalidReply),
  }

  Ok((envelope.reply, text, socket))
}

impl Reply {
  fn answer(self) -> Result<Answer, Error> {
    let status = match self {
      Self::InvalidGeometry => "invalid window geometry",
      Self::InvalidRatio => "invalid split ratio",
      Self::ConfigurationFailed { message } => return Err(Error::Io(io::Error::other(message))),
      Self::InvalidBinding => "invalid keyboard shortcut",
      Self::InvalidRequest => "invalid request",
      Self::UnsupportedVersion => "unsupported version",
      Self::UnknownScript => "unknown script",
      Self::UnknownWindow => "unknown window",
      Self::UnknownOutput => "unknown display",
      Self::NoFocusedWindow => "no focused window",
      Self::FloatingWindow => "floating window",
      Self::NotPinnable => "only floating windows on regular workspaces can be pinned",
      Self::InvalidWorkspaceOffset => "workspace offset is outside the numbered workspaces",
      Self::DisplayPowerUnsupported => return Err(Error::Unsupported),
      Self::DisplayPowerFailed { message } => return Err(Error::Io(io::Error::other(message))),
      Self::OutputConfigurationRejected { message } => {
        return Err(Error::OutputConfigurationRejected(message));
      }
      Self::Workspaces { workspaces } => return Ok(Answer::Workspaces(workspaces)),
      Self::Outputs { outputs } => return Ok(Answer::Outputs(outputs)),
      Self::SessionProtection { state } => {
        return Ok(Answer::SessionProtection(Protection::from(state)));
      }
      Self::Applied => return Ok(Answer::Applied),
    };

    Err(Error::Rejected(status))
  }
}

fn applied(answer: Answer) -> Result<(), Error> {
  match answer {
    Answer::Applied => Ok(()),
    Answer::Workspaces(_) | Answer::Outputs(_) | Answer::SessionProtection(_) => {
      Err(Error::InvalidReply)
    }
  }
}

pub struct WorkspaceState {
  pub active: Option<Workspace>,
  pub numbered: Vec<Workspace>,
}

pub fn workspace_state(at: &Path) -> Result<WorkspaceState, Error> {
  let (state, _text) = workspace_reply(at)?;

  Ok(state)
}

#[doc = "The existing bar's workspace buttons dispatch numeric IDs."]
fn workspace_reply(at: &Path) -> Result<(WorkspaceState, String), Error> {
  let (answer, text) = exchange(at, Command::Workspaces)?;
  let workspaces = match answer {
    Answer::Workspaces(workspaces) => workspaces,
    Answer::Outputs(_) | Answer::SessionProtection(_) | Answer::Applied => {
      return Err(Error::InvalidReply);
    }
  };
  let mut active = None;
  let mut list = Vec::new();

  for entry in workspaces {
    let id = match entry.id {
      WorkspaceKey::Number(id) => id,
      WorkspaceKey::Label(_name) => continue,
    };
    let Ok(windows) = fitted(entry.windows);
    let workspace = Workspace {
      id: i64::from(id.get()),
      named: id.to_string(),
      windows: Some(windows),
    };

    match entry.active {
      Selection::Active => active = Some(workspace.clone()),
      Selection::Inactive => {}
    }

    list.push(workspace);
  }

  Ok((
    WorkspaceState {
      active,
      numbered: list,
    },
    text,
  ))
}

pub fn output_configurations(at: &Path) -> Result<(Vec<Output>, String), Error> {
  let (answer, text) = exchange(at, Command::OutputConfigurations)?;
  let outputs = match answer {
    Answer::Outputs(outputs) => outputs,
    Answer::Workspaces(_) | Answer::SessionProtection(_) | Answer::Applied => {
      return Err(Error::InvalidReply);
    }
  };
  let displays = displays(&outputs)?;
  Ok((displays, text))
}

fn displays(outputs: &[OutputEntry]) -> Result<Vec<Output>, Error> {
  let displays = outputs
    .iter()
    .map(|output| {
      let identifier = output.identifier.ok_or(Error::InvalidReply)?;
      let (x, y) = output.x.zip(output.y).ok_or(Error::InvalidReply)?;
      let focus = output.focused.ok_or(Error::InvalidReply)?;

      Ok(Output {
        id: i64::from(identifier),
        connector: output.name.to_string(),
        make: String::new(),
        model: String::new(),
        serial: String::new(),
        physical_size_mm: None,
        mode: (i64::from(output.mode_width), i64::from(output.mode_height)),
        refresh: RefreshHertz(f64::from(output.refresh_millihertz) / 1000.0),
        available_modes: output
          .available_modes
          .iter()
          .map(|mode| Mode {
            size: (i64::from(mode.width), i64::from(mode.height)),
            refresh: RefreshHertz(f64::from(mode.refresh_millihertz) / 1000.0),
          })
          .collect(),
        position: (i64::from(x), i64::from(y)),
        scale: OutputScale(f64::from(output.scale_percent) / 100.0),
        transform: output.transform,
        mirror: None,
        active: None,
        focused: match focus {
          Selection::Active => OutputFocus::Focused,
          Selection::Inactive => OutputFocus::Unfocused,
        },
      })
    })
    .collect::<Result<Vec<_>, Error>>()?;

  Ok(displays)
}

pub fn configure_output(
  at: &Path,
  identifier: i64,
  rule: OutputRule<'_>,
) -> Result<OutputScale, Error> {
  match Equality::from(rule.mirror.is_none()) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::Unsupported),
  }

  let output = u32::try_from(identifier).map_err(|_| Error::InvalidOutputConfiguration)?;
  let width = u32::try_from(rule.mode.0).map_err(|_| Error::InvalidOutputConfiguration)?;
  let height = u32::try_from(rule.mode.1).map_err(|_| Error::InvalidOutputConfiguration)?;
  let x = i32::try_from(rule.position.0).map_err(|_| Error::InvalidOutputConfiguration)?;
  let y = i32::try_from(rule.position.1).map_err(|_| Error::InvalidOutputConfiguration)?;
  let scale = rule.scale.0 * 100.0;
  let frequency = rule.refresh.0 * 1000.0;

  match Equality::from(
    (1.0..=f64::from(u16::MAX)).contains(&scale)
      && (1.0..=f64::from(u32::MAX)).contains(&frequency),
  ) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::InvalidOutputConfiguration),
  }

  let Ok(scale_percent) = whole_u16(scale);
  let Ok(refresh_millihertz) = whole_u32(frequency);
  let settings = OutputConfiguration {
    mode: AvailableMode {
      width,
      height,
      refresh_millihertz,
    },
    x,
    y,
    scale_percent,
    transform: rule.transform,
  };
  let (answer, _) = exchange(
    at,
    Command::ConfigureOutput {
      output,
      connector: rule.connector.to_owned(),
      settings,
    },
  )?;
  applied(answer)?;

  Ok(OutputScale(f64::from(scale_percent) / 100.0))
}

pub(crate) fn dispatch(at: &Path, action: Action) -> Result<(), Error> {
  let request = match action {
    Action::MoveWorkspace { target, carrying } => {
      let workspace = match target {
        WorkspaceTarget::Number(id) => {
          let narrowed = u32::try_from(id).map_err(|_| Error::InvalidWorkspace)?;
          let number =
            std::num::NonZeroU32::try_from(narrowed).map_err(|_| Error::InvalidWorkspace)?;
          let Ok(absolute) = ControlWorkspace::number(number);

          absolute
        }
        WorkspaceTarget::Relative(step) => ControlWorkspace::Relative(step),
      };

      match carrying {
        Carrying::None => Command::SwitchWorkspace { workspace },
        Carrying::Window => Command::MoveWindowToWorkspace {
          id: None,
          workspace,
          visit: RequestedVisit::Switch,
        },
      }
    }
    Action::Focus(direction) => {
      Command::FocusDirection {
        direction,
      }
    }
    Action::Tile(TileChange::Swap(direction)) => {
      Command::SwapDirection {
        direction,
      }
    }
    Action::Tile(TileChange::ToggleSplit) => Command::ToggleSplit,
    Action::CloseWindow => Command::CloseWindow { id: None },
    Action::ToggleFullscreen => Command::ToggleFullscreen { id: None },
    Action::Tile(TileChange::Resize(direction)) => {
      let (x, y) = match direction {
        RequestedDirection::Left => (-32, 0),
        RequestedDirection::Right => (32, 0),
        RequestedDirection::Up => (0, -32),
        RequestedDirection::Down => (0, 32),
      };
      Command::ResizeWindow { id: None, x, y }
    }
    Action::Tile(TileChange::MoveToRoot) => Command::MoveToRoot,
    Action::Tile(TileChange::Place { column, edge }) => {
      let (shell, _) = snapshot(at)?;
      let clients = shell.clients()?;
      let active = shell.active_window()?;
      let window = active.ok_or(Error::Rejected("no focused window"))?;
      let Ok(anchor) = crate::tile_position::anchor(&clients, &window, column, edge);
      let target = match anchor {
        Some(address) => address,
        None => return Ok(()),
      };
      let side = match edge {
        crate::TileEdge::Above => RequestedDirection::Up,
        crate::TileEdge::Below => RequestedDirection::Down,
      };
      let moving = shell.window(&window.address)?;
      let beside = shell.window(&target)?;
      Command::PlaceBeside {
        id: moving.id,
        anchor: beside.id,
        side,
      }
    }
  };
  let (answer, _text) = exchange(at, request)?;

  applied(answer)
}

pub struct ShortcutFeed(std::os::unix::net::UnixDatagram);

impl std::os::fd::AsFd for ShortcutFeed {
  fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
    self.0.as_fd()
  }
}

impl ShortcutFeed {
  pub fn register(at: &Path, shortcuts: Vec<Shortcut>) -> Result<Self, Error> {
    let (reply, _, socket) = transaction::<Reply>(at, Command::RegisterShortcuts { shortcuts })?;
    let answer = reply.answer()?;
    applied(answer)?;
    run_shared(unix_datagram::nonblocking(), &socket).map_err(Error::Io)?;
    Ok(Self(socket))
  }

  pub fn pressed(&self) -> Result<Option<u32>, Error> {
    let mut buffer = [0; 5];

    match run_shared(unix_datagram::receive(&mut buffer), &self.0) {
      Ok(4) => {
        let [a, b, c, d, _] = buffer;
        Ok(Some(u32::from_le_bytes([a, b, c, d])))
      }
      Ok(_) => Err(Error::InvalidReply),
      Err(why) => match why.kind().cmp(&io::ErrorKind::WouldBlock) {
        std::cmp::Ordering::Equal => Ok(None),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Error::Io(why)),
      },
    }
  }
}

pub(crate) fn start(program: std::process::Command) -> Result<crate::DispatchResult, Never> {
  result(spawn(program).map(|_| ()))
}

fn spawn(mut program: std::process::Command) -> Result<u32, Error> {
  use console_core_time::Effect;
  use console_operating_system_linux::program_runtime::commands::reap_in_background;
  use console_program_lifetime::let_go;
  program.stdin(std::process::Stdio::null());

  match let_go().run(&mut program) {
    Ok(child) => {
      let Ok(pid) = child.id();
      let Ok(()) = reap_in_background(child);
      Ok(pid)
    }
    Err(fault) => Err(Error::Io(fault)),
  }
}

#[doc = "RGB multipliers, with 256 representing the unchanged channel."]
pub fn set_color_gains(at: &Path, matrix: [f64; 3]) -> Result<(), Error> {
  let gains = matrix.map(|value| {
    let Ok(gain) = whole_u16(value.clamp(0.0, 2.0) * 256.0);
    gain
  });
  let (reply, _) = exchange(at, Command::SetColorGains { gains })?;
  applied(reply)
}
