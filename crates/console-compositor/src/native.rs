//! Client for the Console session's control socket.

mod record;
pub mod startup;
pub use record::{CONTROL_RECORD, ControlRecord};

use std::collections::BTreeMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use console_compositor_core::output::Power;
pub use console_compositor_core::session::{GuardedStop, Protection};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index, whole_u16, whole_u32};
use console_core_time::Duration;
pub use console_operating_system::unix_datagram::LocalDatagrams;
use console_operating_system::unix_datagram::{self, Datagrams, Timeouts};
use console_operating_system::unix_stream::{self, Connector};
pub use console_operating_system::{Effect, run_shared};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::setup::{Mode, Output, OutputFocus, OutputRule, OutputScale, RefreshHertz};
use crate::tile_position::{Motion, Move, Placement};
use crate::{
  Action, Carrying, Layer, Monitor, RequestedDirection, ResizeScope, TileChange, Workspace,
  WorkspaceTarget,
};

mod actions;
mod launch;
pub(crate) use launch::start_with_rules;
mod shell;
pub(crate) use actions::{ConfigurationStep, Step, result, run_steps, steps};
pub use shell::Shell;
pub(crate) use shell::snapshot;

const PATIENCE: Duration = Duration::from_millis(250);
const LAYOUT_PATIENCE: Duration = Duration::from_secs(1);
const SLOW_REQUEST_PATIENCE: Duration = Duration::from_secs(3);

pub fn control_path(display: &Path) -> Result<PathBuf, Never> {
  let mut path = display.as_os_str().to_os_string();
  path.push(".control");

  Ok(PathBuf::from(path))
}

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Error {
    Io(fault: io::Error) => fault,
    Json(fault: serde_json::Error) => fault,
    Unsupported => "the Console compositor does not support this operation",
    InvalidWorkspace => "workspace number must be a positive 32-bit integer",
    InvalidReply => "unexpected reply from the Console compositor",
    InvalidOutputConfiguration => "invalid display settings",
    OutputConfigurationRejected(message: String) => message,
    Rejected(status: &'static str) =>
      "the Console compositor rejected the request ({status})",
  }
}

impl std::error::Error for Error {}

#[must_use = "this effect does nothing until it is run"]
pub fn subscribe<Sockets: Connector>(
  control: &Path,
) -> impl Effect<UnixStream, io::Error, Sockets> {
  move |sockets: &mut Sockets| {
    let events = control.with_extension("events");

    unix_stream::connect_nonblocking(&events).run(sockets)
  }
}

pub enum WorkspaceUpdate {
  Modified,
  Pending,
  Disconnected,
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_update<'a>() -> impl Effect<WorkspaceUpdate, io::Error, &'a UnixStream> {
  move |stream: &mut &'a UnixStream| {
    let mut buffer = [0; 4096];

    match run_shared(unix_stream::read_available(&mut buffer), *stream) {
      Ok([]) => Ok(WorkspaceUpdate::Disconnected),
      Ok(events) => updated_events(events),
      Err(fault) => failed_update(fault),
    }
  }
}

fn updated_events(events: &[u8]) -> Result<WorkspaceUpdate, io::Error> {
  for version in events {
    match version {
      1 => {}
      _ => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "unknown compositor notification",
        ));
      }
    }
  }

  Ok(WorkspaceUpdate::Modified)
}

fn failed_update(fault: io::Error) -> Result<WorkspaceUpdate, io::Error> {
  match fault.kind() {
    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(WorkspaceUpdate::Pending),
    _ => Err(fault),
  }
}

use console_compositor_commands::workspace::{
  ControlWorkspace, ToggleSpecialWorkspace, parse_special,
};
pub use console_compositor_commands::{CONTROL_ENV, LockBehavior, RepeatMode, Shortcut};
use console_compositor_commands::{
  Command, Envelope, OutputConfiguration, OutputRequest, ProtectionSnapshot, RequestedPower,
  RequestedVisit, VERSION,
};
use console_core_display_modes::AvailableMode;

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

#[must_use = "this effect does nothing until it is run"]
pub fn session_protection<Sockets: Datagrams>(
  at: &Path,
) -> impl Effect<Protection, Error, Sockets> {
  move |sockets: &mut Sockets| {
    let (answer, _text) = exchange(sockets, at, Command::SessionProtection)?;

    match answer {
      Answer::SessionProtection(state) => Ok(state),
      Answer::Workspaces(_) | Answer::Outputs(_) | Answer::Applied => Err(Error::InvalidReply),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn stop_when_unlocked<Sockets: Datagrams>(
  at: &Path,
) -> impl Effect<GuardedStop, Error, Sockets> {
  move |sockets: &mut Sockets| {
    let (answer, _text) = exchange(sockets, at, Command::StopWhenUnlocked)?;

    stop_reply(answer)
  }
}

#[doc = "An unlocked snapshot answers a query. Only Applied acknowledges the stop."]
fn stop_reply(answer: Answer) -> Result<GuardedStop, Error> {
  match answer {
    Answer::Applied => Ok(GuardedStop::Accepted),
    Answer::SessionProtection(state) => {
      let Ok(decision) = state.guarded_stop();

      match decision {
        GuardedStop::Accepted => Err(Error::InvalidReply),
        GuardedStop::RefusedWhileSecuring | GuardedStop::RefusedWhileLocked => Ok(decision),
      }
    }
    Answer::Workspaces(_) | Answer::Outputs(_) => Err(Error::InvalidReply),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_display_power<Sockets: Datagrams>(
  at: &Path,
  power: Power,
) -> impl Effect<(), Error, Sockets> {
  move |sockets: &mut Sockets| {
    let requested = match power {
      Power::On => RequestedPower::On,
      Power::Off => RequestedPower::Off,
    };
    let (answer, _text) = exchange(sockets, at, Command::SetDisplayPower { power: requested })?;

    applied(answer)
  }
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
  #[serde(with = "console_compositor_commands::display")]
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
#[must_use = "this effect does nothing until it is run"]
pub fn send<Sockets: Datagrams>(
  at: &Path,
  command: Command,
) -> impl Effect<serde_json::Value, Error, Sockets> {
  move |sockets: &mut Sockets| {
    let (reply, _) = receive(sockets, at, command)?;
    Ok(reply)
  }
}

fn exchange(
  sockets: &mut impl Datagrams,
  at: &Path,
  request: Command,
) -> Result<(Answer, String), Error> {
  let (reply, text) = receive::<Reply>(sockets, at, request)?;
  let answer = reply.answer()?;
  Ok((answer, text))
}

fn receive<T: serde::de::DeserializeOwned>(
  sockets: &mut impl Datagrams,
  at: &Path,
  request: Command,
) -> Result<(T, String), Error> {
  let (reply, text, _) = transaction(sockets, at, request)?;
  Ok((reply, text))
}

fn transaction<T: serde::de::DeserializeOwned>(
  sockets: &mut impl Datagrams,
  at: &Path,
  request: Command,
) -> Result<(T, String, std::os::unix::net::UnixDatagram), Error> {
  let Ok(patience) = request_patience(&request);
  let packet = serde_json::to_vec(&Envelope {
    version: VERSION,
    request,
  })
  .map_err(Error::Json)?;
  let socket = opened_socket(sockets, at, patience)?;
  run_shared(unix_datagram::send(&packet), &socket).map_err(Error::Io)?;
  let (text, envelope) = read_envelope(&socket)?;

  Ok((envelope.reply, text, socket))
}

fn opened_socket(
  sockets: &mut impl Datagrams,
  at: &Path,
  patience: Duration,
) -> Result<std::os::unix::net::UnixDatagram, Error> {
  let socket = unix_datagram::unnamed().run(sockets).map_err(Error::Io)?;
  let limits = Timeouts {
    receive: patience,
    send: patience,
  };
  run_shared(unix_datagram::timeouts(limits), &socket).map_err(Error::Io)?;
  run_shared(unix_datagram::connect(at), &socket).map_err(Error::Io)?;

  Ok(socket)
}

fn read_envelope<T: serde::de::DeserializeOwned>(
  socket: &std::os::unix::net::UnixDatagram,
) -> Result<(String, EnvelopeReply<T>), Error> {
  let mut buffer = vec![0; const { 256 * 1024 }];
  let Ok(capacity) = fixed_index(buffer.len());
  let received_bytes =
    run_shared(unix_datagram::receive(&mut buffer), socket).map_err(Error::Io)?;

  match received_bytes.cmp(&capacity) {
    std::cmp::Ordering::Less => decode_envelope(buffer, received_bytes),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Err(Error::InvalidReply),
  }
}

fn decode_envelope<T: serde::de::DeserializeOwned>(
  mut buffer: Vec<u8>,
  received_bytes: u64,
) -> Result<(String, EnvelopeReply<T>), Error> {
  let Ok(used) = index(received_bytes);
  buffer.truncate(used);
  let text = String::from_utf8(buffer).map_err(|_encoding| Error::InvalidReply)?;
  let envelope: EnvelopeReply<T> = serde_json::from_str(&text).map_err(Error::Json)?;

  match Equality::from(envelope.version == VERSION) {
    Equality::Equal => Ok((text, envelope)),
    Equality::Unequal => Err(Error::InvalidReply),
  }
}

fn request_patience(request: &Command) -> Result<Duration, Never> {
  Ok(match request {
    // The idle daemon must still confirm a lock when drawing a frame takes
    // longer than the ordinary control socket timeout.
    Command::SessionProtection
    | Command::Shell
    | Command::PlaceBeside { .. }
    | Command::MoveWindowToWorkspace { .. }
    | Command::ResizeWindow { .. }
    | Command::ResizeAligned { .. } => LAYOUT_PATIENCE,
    Command::SetLayouts { .. }
    | Command::SwitchLayout { .. }
    | Command::SetColorGains { .. }
    | Command::SetDisplayPower { .. } => SLOW_REQUEST_PATIENCE,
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
    | Command::WorkspaceToOutput { .. }
    | Command::MoveToRoot
    | Command::SwapSplit
    | Command::DisconnectWindow { .. }
    | Command::PasteInto { .. }
    | Command::RegisterShortcuts { .. }
    | Command::FocusWindow { .. }
    | Command::FocusOutput { .. }
    | Command::ToggleSpecialWorkspace(_)
    | Command::ToggleFloating { .. }
    | Command::SetFloatingGeometry { .. }
    | Command::SetSplitRatio { .. }
    | Command::ReloadConfiguration
    | Command::Workspaces
    | Command::OutputConfigurations
    | Command::ConfigureOutput { .. }
    | Command::ConfigureOutputs { .. }
    | Command::StopWhenUnlocked
    | Command::SwitchWorkspace { .. }
    | Command::FocusDirection { .. }
    | Command::SwapDirection { .. }
    | Command::CloseWindow { .. }
    | Command::ToggleFullscreen { .. }
    | Command::ToggleSplit => PATIENCE,
  })
}

impl Reply {
  fn answer(self) -> Result<Answer, Error> {
    match self {
      Self::InvalidGeometry => Err(Error::Rejected("invalid window geometry")),
      Self::InvalidRatio => Err(Error::Rejected("invalid split ratio")),
      Self::ConfigurationFailed { message } => Err(Error::Io(io::Error::other(message))),
      Self::InvalidBinding => Err(Error::Rejected("invalid keyboard shortcut")),
      Self::InvalidRequest => Err(Error::Rejected("invalid request")),
      Self::UnsupportedVersion => Err(Error::Rejected("unsupported version")),
      Self::UnknownScript => Err(Error::Rejected("unknown script")),
      Self::UnknownWindow => Err(Error::Rejected("unknown window")),
      Self::UnknownOutput => Err(Error::Rejected("unknown display")),
      Self::NoFocusedWindow => Err(Error::Rejected("no focused window")),
      Self::FloatingWindow => Err(Error::Rejected("floating window")),
      Self::NotPinnable => Err(Error::Rejected(
        "only floating windows on regular workspaces can be pinned",
      )),
      Self::InvalidWorkspaceOffset => Err(Error::Rejected(
        "workspace offset is outside the numbered workspaces",
      )),
      Self::DisplayPowerUnsupported => Err(Error::Unsupported),
      Self::DisplayPowerFailed { message } => Err(Error::Io(io::Error::other(message))),
      Self::Outputs { outputs } => Ok(Answer::Outputs(outputs)),
      Self::SessionProtection { state } => Ok(Answer::SessionProtection(Protection::from(state))),
      Self::Applied => Ok(Answer::Applied),
      Self::OutputConfigurationRejected { message } => {
        Err(Error::OutputConfigurationRejected(message))
      }
      Self::Workspaces { workspaces } => Ok(Answer::Workspaces(workspaces)),
    }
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

#[must_use = "this effect does nothing until it is run"]
pub fn workspace_state<Sockets: Datagrams>(
  at: &Path,
) -> impl Effect<WorkspaceState, Error, Sockets> {
  move |sockets: &mut Sockets| {
    let (state, _text) = workspace_reply(sockets, at)?;

    Ok(state)
  }
}

#[doc = "The existing bar's workspace buttons dispatch numeric IDs."]
fn workspace_reply(
  sockets: &mut impl Datagrams,
  at: &Path,
) -> Result<(WorkspaceState, String), Error> {
  let (answer, text) = exchange(sockets, at, Command::Workspaces)?;
  let workspaces = match answer {
    Answer::Workspaces(workspaces) => workspaces,
    Answer::Outputs(_) | Answer::SessionProtection(_) | Answer::Applied => {
      return Err(Error::InvalidReply);
    }
  };
  let state = numbered_workspaces(workspaces)?;

  Ok((state, text))
}

fn numbered_workspaces(workspaces: Vec<WorkspaceEntry>) -> Result<WorkspaceState, Error> {
  let mut active = None;
  let mut list = Vec::new();

  for entry in workspaces {
    numbered_workspace(&mut active, &mut list, entry)?;
  }

  Ok(WorkspaceState {
    active,
    numbered: list,
  })
}

fn numbered_workspace(
  active: &mut Option<Workspace>,
  list: &mut Vec<Workspace>,
  entry: WorkspaceEntry,
) -> Result<(), Error> {
  let id = match entry.id {
    WorkspaceKey::Number(id) => id,
    WorkspaceKey::Label(_name) => return Ok(()),
  };
  let Ok(windows) = fitted(entry.windows);
  let workspace = Workspace {
    id: i64::from(id.get()),
    named: id.to_string(),
    windows: Some(windows),
  };

  match entry.active {
    Selection::Active => *active = Some(workspace.clone()),
    Selection::Inactive => {}
  }

  list.push(workspace);

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn output_configurations<Sockets: Datagrams>(
  at: &Path,
) -> impl Effect<(Vec<Output>, String), Error, Sockets> {
  move |sockets: &mut Sockets| {
    let (answer, text) = exchange(sockets, at, Command::OutputConfigurations)?;
    let outputs = match answer {
      Answer::Outputs(outputs) => outputs,
      Answer::Workspaces(_) | Answer::SessionProtection(_) | Answer::Applied => {
        return Err(Error::InvalidReply);
      }
    };
    let displays = displays(&outputs)?;
    Ok((displays, text))
  }
}

fn displays(outputs: &[OutputEntry]) -> Result<Vec<Output>, Error> {
  let displays = outputs
    .iter()
    .map(display_of)
    .collect::<Result<Vec<_>, Error>>()?;

  Ok(displays)
}

fn display_of(output: &OutputEntry) -> Result<Output, Error> {
  let identifier = output.identifier.ok_or(Error::InvalidReply)?;
  let (x, y) = output.x.zip(output.y).ok_or(Error::InvalidReply)?;
  let focus = output.focused.ok_or(Error::InvalidReply)?;
  let Ok(focused) = display_focus(focus);
  let Ok(available_modes) = display_modes(output);

  Ok(Output {
    id: i64::from(identifier),
    connector: output.name.to_string(),
    make: String::new(),
    model: String::new(),
    serial: String::new(),
    physical_size_mm: None,
    mode: (i64::from(output.mode_width), i64::from(output.mode_height)),
    refresh: RefreshHertz(f64::from(output.refresh_millihertz) / 1000.0),
    available_modes,
    position: (i64::from(x), i64::from(y)),
    scale: OutputScale(f64::from(output.scale_percent) / 100.0),
    transform: output.transform,
    mirror: None,
    active: None,
    focused,
  })
}

fn display_focus(focus: Selection) -> Result<OutputFocus, Never> {
  Ok(match focus {
    Selection::Active => OutputFocus::Focused,
    Selection::Inactive => OutputFocus::Unfocused,
  })
}

fn display_modes(output: &OutputEntry) -> Result<Vec<Mode>, Never> {
  Ok(
    output
      .available_modes
      .iter()
      .map(|mode| Mode {
        size: (i64::from(mode.width), i64::from(mode.height)),
        refresh: RefreshHertz(f64::from(mode.refresh_millihertz) / 1000.0),
      })
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn configure_output<Sockets: Datagrams>(
  at: &Path,
  identifier: i64,
  rule: OutputRule<'_>,
) -> impl Effect<OutputScale, Error, Sockets> {
  move |sockets: &mut Sockets| {
    let request = configured_output(identifier, rule)?;
    let scale_percent = request.settings.scale_percent;
    let (answer, _) = exchange(
      sockets,
      at,
      Command::ConfigureOutput {
        output: request.output,
        connector: request.connector,
        settings: request.settings,
      },
    )?;
    applied(answer)?;

    Ok(OutputScale(f64::from(scale_percent) / 100.0))
  }
}

#[doc = "Send all changes together. Keep the original command for single-output requests."]
#[must_use = "this effect does nothing until it is run"]
pub fn configure_outputs<'a, Sockets: Datagrams>(
  at: &Path,
  rules: &[(i64, OutputRule<'a>)],
) -> impl Effect<BTreeMap<(i64, &'a str), OutputScale>, Error, Sockets> {
  move |sockets: &mut Sockets| {
    match rules {
      [] => return Err(Error::InvalidOutputConfiguration),
      [(id, rule)] => {
        let scale = configure_output(at, *id, *rule).run(sockets)?;
        return Ok(BTreeMap::from([((*id, rule.connector), scale)]));
      }
      [_, _, ..] => {}
    }

    let mut scales = BTreeMap::new();
    let mut outputs = Vec::new();

    for (id, rule) in rules {
      let request = configured_output(*id, *rule)?;
      let scale = OutputScale(f64::from(request.settings.scale_percent) / 100.0);
      let _previous = scales.insert((*id, rule.connector), scale);
      outputs.push(request);
    }

    let (answer, _) = exchange(sockets, at, Command::ConfigureOutputs { outputs })?;
    applied(answer)?;
    Ok(scales)
  }
}

fn configured_output(identifier: i64, rule: OutputRule<'_>) -> Result<OutputRequest, Error> {
  match Equality::from(rule.mirror.is_none()) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::Unsupported),
  }

  let output = u32::try_from(identifier).map_err(|_| Error::InvalidOutputConfiguration)?;
  let (width, height, x, y) = geometry(rule)?;
  let (scale_percent, refresh_millihertz) = output_rates(rule)?;

  Ok(OutputRequest {
    output,
    connector: rule.connector.to_owned(),
    settings: OutputConfiguration {
      mode: AvailableMode {
        width,
        height,
        refresh_millihertz,
      },
      x,
      y,
      scale_percent,
      transform: rule.transform,
    },
  })
}

fn geometry(rule: OutputRule<'_>) -> Result<(u32, u32, i32, i32), Error> {
  let width = u32::try_from(rule.mode.0).map_err(|_| Error::InvalidOutputConfiguration)?;
  let height = u32::try_from(rule.mode.1).map_err(|_| Error::InvalidOutputConfiguration)?;
  let x = i32::try_from(rule.position.0).map_err(|_| Error::InvalidOutputConfiguration)?;
  let y = i32::try_from(rule.position.1).map_err(|_| Error::InvalidOutputConfiguration)?;
  Ok((width, height, x, y))
}

fn output_rates(rule: OutputRule<'_>) -> Result<(u16, u32), Error> {
  let scale = rule.scale.0 * 100.0;
  let frequency = rule.refresh.0 * 1000.0;

  let contains_equality = match Equality::from((1.0..=f64::from(u16::MAX)).contains(&scale)) {
    Equality::Equal => Equality::from((1.0..=f64::from(u32::MAX)).contains(&frequency)),
    Equality::Unequal => Equality::Unequal,
  };

  match contains_equality {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::InvalidOutputConfiguration),
  }

  let Ok(scale_percent) = whole_u16(scale);
  let Ok(refresh_millihertz) = whole_u32(frequency);
  Ok((scale_percent, refresh_millihertz))
}

pub(crate) fn dispatch(at: &Path, action: Action) -> Result<(), Error> {
  let command = match action {
    Action::MoveWorkspace { target, carrying } => {
      return dispatch_workspace(at, target, carrying);
    }
    Action::Focus(direction) => Command::FocusDirection { direction },
    Action::CloseWindow => Command::CloseWindow { id: None },
    Action::ToggleFullscreen => Command::ToggleFullscreen { id: None },
    Action::Tile(change) => return dispatch_tile(at, change),
  };
  send_command(at, command)
}

fn send_command(at: &Path, command: Command) -> Result<(), Error> {
  let (answer, _text) = exchange(&mut LocalDatagrams, at, command)?;
  applied(answer)
}

fn dispatch_workspace(
  at: &Path,
  target: WorkspaceTarget,
  carrying: Carrying,
) -> Result<(), Error> {
  let workspace = match target {
    WorkspaceTarget::Number(id) => {
      let absolute = numbered_workspace_target(id)?;

      absolute
    }
    WorkspaceTarget::Relative(step) => ControlWorkspace::Relative(step),
  };

  let command = match carrying {
    Carrying::None => Command::SwitchWorkspace { workspace },
    Carrying::Window => Command::MoveWindowToWorkspace {
      id: None,
      workspace,
      visit: RequestedVisit::Switch,
    },
  };
  send_command(at, command)
}

fn numbered_workspace_target(id: i64) -> Result<ControlWorkspace, Error> {
  let narrowed = u32::try_from(id).map_err(|_| Error::InvalidWorkspace)?;
  let number = std::num::NonZeroU32::try_from(narrowed).map_err(|_| Error::InvalidWorkspace)?;
  let Ok(absolute) = ControlWorkspace::number(number);

  Ok(absolute)
}

fn dispatch_tile(at: &Path, change: TileChange) -> Result<(), Error> {
  let command = match change {
    TileChange::Swap(direction) => Command::SwapDirection { direction },
    TileChange::ToggleSplit => Command::ToggleSplit,
    TileChange::Resize(scope, direction) => {
      let Ok(resize) = resize_command(scope, direction);
      resize
    }
    TileChange::MoveToRoot => Command::MoveToRoot,
    TileChange::Place { column, edge } => return positioned(at, Placement { column, edge }),
  };

  send_command(at, command)
}

fn resize_command(scope: ResizeScope, direction: RequestedDirection) -> Result<Command, Never> {
  Ok(match scope {
    ResizeScope::Aligned => Command::ResizeAligned { direction },
    ResizeScope::Window => {
      let Ok((x, y)) = direction.resize_delta();
      Command::ResizeWindow { id: None, x, y }
    }
  })
}

fn positioned(at: &Path, placement: Placement) -> Result<(), Error> {
  let (shell, _) = snapshot(at)?;
  let plan = focused_plan(&shell, placement)?;
  apply_position(at, &shell, plan)
}

fn focused_plan(shell: &Shell, placement: Placement) -> Result<Option<Move>, Error> {
  let clients = shell.clients()?;
  let active = shell.active_window()?;
  let window = active.ok_or(Error::Rejected("no focused window"))?;
  let Ok(plan) = crate::tile_position::plan(&clients, &window, placement);
  Ok(plan)
}

fn apply_position(at: &Path, shell: &Shell, plan: Option<Move>) -> Result<(), Error> {
  let movement = match plan {
    Some(movement) => movement,
    None => return Ok(()),
  };

  match movement.motion {
    Motion::Swap(direction) => send_command(at, Command::SwapDirection { direction }),
    Motion::Insert(insertion) => {
      let Ok(operations) = insertion.operations(&movement.moving);
      let Ok(steps) = steps(operations.into_iter());
      actions::apply_batch(at, shell, &steps)
    }
  }
}

pub struct ShortcutFeed(std::os::unix::net::UnixDatagram);

impl std::os::fd::AsFd for ShortcutFeed {
  fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
    self.0.as_fd()
  }
}

impl ShortcutFeed {
  #[must_use = "this effect does nothing until it is run"]
  pub fn register<Sockets: Datagrams>(
    at: &Path,
    shortcuts: Vec<Shortcut>,
  ) -> impl Effect<Self, Error, Sockets> {
    move |sockets: &mut Sockets| {
      let (reply, _, socket) =
        transaction::<Reply>(sockets, at, Command::RegisterShortcuts { shortcuts })?;
      let answer = reply.answer()?;
      applied(answer)?;
      run_shared(unix_datagram::nonblocking(), &socket).map_err(Error::Io)?;
      Ok(Self(socket))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn pressed<'a>() -> impl Effect<Option<u32>, Error, &'a Self> {
    move |feed: &mut &'a Self| {
      let mut buffer = [0; 5];

      match run_shared(unix_datagram::receive(&mut buffer), &feed.0) {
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
}

pub(crate) fn start(program: std::process::Command) -> Result<crate::DispatchResult, Never> {
  result(spawn(program).map(|_| ()))
}

fn spawn(mut program: std::process::Command) -> Result<u32, Error> {
  use console_operating_system::program_runtime::commands::spawn_in_background;
  program.stdin(std::process::Stdio::null());

  let child = spawn_in_background().run(&mut program).map_err(Error::Io)?;
  Ok(child.id)
}

#[doc = "RGB multipliers, with 256 representing the unchanged channel."]
#[must_use = "this effect does nothing until it is run"]
pub fn set_color_gains<Sockets: Datagrams>(
  at: &Path,
  matrix: [f64; 3],
) -> impl Effect<(), Error, Sockets> {
  move |sockets: &mut Sockets| {
    let gains = matrix.map(|value| {
      let Ok(gain) = whole_u16(value.clamp(0.0, 2.0) * 256.0);
      gain
    });
    confirm_color_gains(sockets, |provider| {
      let (reply, _) = exchange(provider, at, Command::SetColorGains { gains })?;
      applied(reply)
    })
  }
}

#[doc = "Absolute gains can be set once more if the first reply was lost."]
#[doc = "Each exchange owns a fresh socket, so late replies cannot confirm the retry."]
fn confirm_color_gains<Provider>(
  provider: &mut Provider,
  commit: impl Fn(&mut Provider) -> Result<(), Error>,
) -> Result<(), Error> {
  match commit(provider) {
    Ok(()) => Ok(()),
    Err(Error::Io(fault)) => match fault.kind() {
      io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => commit(provider),
      _ => Err(Error::Io(fault)),
    },
    Err(fault) => Err(fault),
  }
}

#[cfg(test)]
mod color_tests {
  use super::*;

  #[test]
  fn a_second_timeout_ends_the_attempt() {
    let mut failures = [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut].into_iter();
    let result = confirm_color_gains(&mut failures, |remaining| match remaining.next() {
      Some(kind) => Err(Error::Io(io::Error::from(kind))),
      None => Ok(()),
    });
    assert!(matches!(result, Err(Error::Io(_))));
    assert_eq!(failures.len(), 0);
  }

  #[test]
  fn a_refusal_is_final() {
    let mut refusal = Some(Error::Rejected("invalid request"));
    let result = confirm_color_gains(&mut refusal, |response| match response.take() {
      Some(fault) => Err(fault),
      None => Ok(()),
    });
    assert!(matches!(result, Err(Error::Rejected("invalid request"))));
  }
}

#[cfg(test)]
mod subscription_tests {
  use super::*;
  use unix_stream::{Address, Mode};

  #[derive(Default)]
  struct Recorder(Vec<PathBuf>);

  impl Connector for Recorder {
    fn connect(&mut self, address: Address<'_>, mode: Mode) -> io::Result<UnixStream> {
      match (address, mode) {
        (Address::Path(path), Mode::Nonblocking) => self.0.push(path.to_owned()),
        _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
      }

      Err(io::Error::from(io::ErrorKind::ConnectionRefused))
    }
  }

  #[test]
  fn running_the_subscription_requests_the_event_socket_once() {
    let path = Path::new("desktop.control");
    let mut recorder = Recorder::default();
    let request = subscribe(path);
    assert!(recorder.0.is_empty());
    let result = request.run(&mut recorder);
    assert_eq!(recorder.0, [PathBuf::from("desktop.events")]);
    assert!(result.is_err_and(|error| error.kind() == io::ErrorKind::ConnectionRefused));
  }
}

#[cfg(test)]
mod stop_tests {
  use super::*;

  fn decode_stop(wire: &str) -> Result<GuardedStop, Error> {
    let reply = serde_json::from_str::<Reply>(wire).map_err(Error::Json)?;
    let answer = reply.answer()?;
    stop_reply(answer)
  }

  #[test]
  fn only_applied_confirms_a_guarded_stop() -> Result<(), Error> {
    let cases = [
      (r#"{"status":"applied"}"#, Some(GuardedStop::Accepted)),
      (
        r#"{"status":"session_protection","state":"securing"}"#,
        Some(GuardedStop::RefusedWhileSecuring),
      ),
      (
        r#"{"status":"session_protection","state":"locked"}"#,
        Some(GuardedStop::RefusedWhileLocked),
      ),
      (
        r#"{"status":"session_protection","state":"unlocked"}"#,
        None,
      ),
      (r#"{"status":"workspaces","workspaces":[]}"#, None),
      (r#"{"status":"outputs","outputs":[]}"#, None),
    ];

    for (wire, expected) in cases {
      let observed = decode_stop(wire);

      match expected {
        Some(decision) => {
          let actual = observed?;
          assert_eq!(actual, decision);
        }
        None => assert!(matches!(observed, Err(Error::InvalidReply))),
      }
    }

    Ok(())
  }
}
