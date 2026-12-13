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
use serde::{Deserialize, Serialize};

use crate::setup::{Mode, Output, OutputFocus, OutputRule, OutputScale, RefreshHertz};
use crate::{
  Action, Carrying, Direction, Layer, Monitor, TileChange, Workspace, WorkspaceTarget,
};

pub const CONTROL_ENV: &str = "CONSOLE_COMPOSITOR_CONTROL";
const VERSION: u16 = 1;
const PATIENCE: Duration = Duration::from_millis(250);
const DISPLAY_POWER_PATIENCE: Duration = Duration::from_secs(3);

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

#[derive(Serialize)]
struct Envelope {
  version: u16,
  request: Request,
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
  Workspaces,
  Outputs,
  OutputConfigurations,
  ConfigureOutput {
    output: u32,
    connector: String,
    settings: OutputConfiguration,
  },
  Layers,
  SessionProtection,
  StopWhenUnlocked,
  SetDisplayPower {
    power: &'static str,
  },
  SwitchWorkspace {
    workspace: Selector,
  },
  MoveWindowToWorkspace {
    workspace: Selector,
    visit: &'static str,
  },
  FocusDirection {
    direction: &'static str,
  },
  SwapDirection {
    direction: &'static str,
  },
  CloseWindow,
  ToggleFullscreen,
  ToggleSplit,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Selector {
  Number(u32),
  Relative(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeReply {
  version: u16,
  reply: Reply,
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
  Layers {
    layers: Vec<LayerEntry>,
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
  UnknownWindow,
  UnknownOutput,
  NoFocusedWindow,
  FloatingWindow,
  InvalidWorkspaceOffset,
}

enum Answer {
  Workspaces(Vec<WorkspaceEntry>),
  Outputs(Vec<OutputEntry>),
  Layers(Vec<LayerEntry>),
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
  let (answer, _text) = exchange(at, Request::SessionProtection)?;

  match answer {
    Answer::SessionProtection(state) => Ok(state),
    Answer::Workspaces(_) | Answer::Outputs(_) | Answer::Layers(_) | Answer::Applied => {
      Err(Error::InvalidReply)
    }
  }
}

pub fn stop_when_unlocked(at: &Path) -> Result<Protection, Error> {
  let (answer, _text) = exchange(at, Request::StopWhenUnlocked)?;

  match answer {
    Answer::Applied => Ok(Protection::Unlocked),
    Answer::SessionProtection(state) => Ok(state),
    Answer::Workspaces(_) | Answer::Outputs(_) | Answer::Layers(_) => Err(Error::InvalidReply),
  }
}

pub fn set_display_power(at: &Path, power: Power) -> Result<(), Error> {
  let requested = match power {
    Power::On => "on",
    Power::Off => "off",
  };
  let (answer, _text) = exchange(at, Request::SetDisplayPower { power: requested })?;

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
  _output: Option<IgnoredAny>,
  #[serde(rename = "focused")]
  _focused: Option<IgnoredAny>,
  #[serde(rename = "fullscreen")]
  _fullscreen: Option<IgnoredAny>,
}

#[derive(Deserialize)]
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

#[derive(Deserialize)]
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
  available_modes: Vec<DisplayMode>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayMode {
  width: u32,
  height: u32,
  refresh_millihertz: u32,
}

#[derive(Serialize)]
struct OutputConfiguration {
  mode: DisplayMode,
  x: i32,
  y: i32,
  scale_percent: u16,
  transform: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerEntry {
  namespace: Box<str>,
  x: i32,
  y: i32,
  width: i32,
  height: i32,
}

#[doc = "Bound each reply at the datagram boundary before decoding any string or collection."]
fn exchange(at: &Path, request: Request) -> Result<(Answer, String), Error> {
  let patience = match request {
    Request::SetDisplayPower { .. } => DISPLAY_POWER_PATIENCE,
    Request::Workspaces
    | Request::Outputs
    | Request::OutputConfigurations
    | Request::ConfigureOutput { .. }
    | Request::Layers
    | Request::SessionProtection
    | Request::StopWhenUnlocked
    | Request::SwitchWorkspace { .. }
    | Request::MoveWindowToWorkspace { .. }
    | Request::FocusDirection { .. }
    | Request::SwapDirection { .. }
    | Request::CloseWindow
    | Request::ToggleFullscreen
    | Request::ToggleSplit => PATIENCE,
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
  let envelope: EnvelopeReply = serde_json::from_str(&text).map_err(Error::Json)?;

  match Equality::from(envelope.version == VERSION) {
    Equality::Equal => {}
    Equality::Unequal => return Err(Error::InvalidReply),
  }

  let answer = envelope.reply.answer()?;

  Ok((answer, text))
}

impl Reply {
  fn answer(self) -> Result<Answer, Error> {
    let status = match self {
      Self::InvalidRequest => "invalid request",
      Self::UnsupportedVersion => "unsupported version",
      Self::UnknownWindow => "unknown window",
      Self::UnknownOutput => "unknown display",
      Self::NoFocusedWindow => "no focused window",
      Self::FloatingWindow => "floating window",
      Self::InvalidWorkspaceOffset => "workspace offset is outside the numbered workspaces",
      Self::DisplayPowerUnsupported => return Err(Error::Unsupported),
      Self::DisplayPowerFailed { message } => return Err(Error::Io(io::Error::other(message))),
      Self::OutputConfigurationRejected { message } => {
        return Err(Error::OutputConfigurationRejected(message));
      }
      Self::Workspaces { workspaces } => return Ok(Answer::Workspaces(workspaces)),
      Self::Outputs { outputs } => return Ok(Answer::Outputs(outputs)),
      Self::Layers { layers } => return Ok(Answer::Layers(layers)),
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
    Answer::Workspaces(_)
    | Answer::Outputs(_)
    | Answer::Layers(_)
    | Answer::SessionProtection(_) => Err(Error::InvalidReply),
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
  let (answer, text) = exchange(at, Request::Workspaces)?;
  let workspaces = match answer {
    Answer::Workspaces(workspaces) => workspaces,
    Answer::Outputs(_) | Answer::Layers(_) | Answer::SessionProtection(_) | Answer::Applied => {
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

pub(crate) fn active_workspace(at: &Path) -> Result<(Option<Workspace>, String), Error> {
  let (state, text) = workspace_reply(at)?;

  Ok((state.active, text))
}

pub(crate) fn workspaces(at: &Path) -> Result<(Vec<Workspace>, String), Error> {
  let (state, text) = workspace_reply(at)?;

  Ok((state.numbered, text))
}

pub(crate) fn outputs(at: &Path) -> Result<(Vec<Monitor>, String), Error> {
  let (answer, text) = exchange(at, Request::Outputs)?;

  match answer {
    Answer::Outputs(outputs) => {
      let monitors = outputs
        .into_iter()
        .map(|output| Monitor {
          named: String::from(output.name),
          size: Some((i64::from(output.mode_width), i64::from(output.mode_height))),
          scale: Some(f64::from(output.scale_percent) / 100.0),
          refresh: Some(f64::from(output.refresh_millihertz) / 1000.0),
          transform: Some(output.transform),
        })
        .collect();

      Ok((monitors, text))
    }
    Answer::Workspaces(_)
    | Answer::Layers(_)
    | Answer::SessionProtection(_)
    | Answer::Applied => Err(Error::InvalidReply),
  }
}

pub fn output_configurations(at: &Path) -> Result<(Vec<Output>, String), Error> {
  let (answer, text) = exchange(at, Request::OutputConfigurations)?;
  let outputs = match answer {
    Answer::Outputs(outputs) => outputs,
    Answer::Workspaces(_)
    | Answer::Layers(_)
    | Answer::SessionProtection(_)
    | Answer::Applied => {
      return Err(Error::InvalidReply);
    }
  };
  let displays = outputs
    .into_iter()
    .map(|output| {
      let identifier = output.identifier.ok_or(Error::InvalidReply)?;
      let (x, y) = output.x.zip(output.y).ok_or(Error::InvalidReply)?;
      let focus = output.focused.ok_or(Error::InvalidReply)?;

      Ok(Output {
        id: i64::from(identifier),
        connector: String::from(output.name),
        make: String::new(),
        model: String::new(),
        serial: String::new(),
        physical_size_mm: None,
        mode: (i64::from(output.mode_width), i64::from(output.mode_height)),
        refresh: RefreshHertz(f64::from(output.refresh_millihertz) / 1000.0),
        available_modes: output
          .available_modes
          .into_iter()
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

  Ok((displays, text))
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
    mode: DisplayMode {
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
    Request::ConfigureOutput {
      output,
      connector: rule.connector.to_owned(),
      settings,
    },
  )?;
  applied(answer)?;

  Ok(OutputScale(f64::from(scale_percent) / 100.0))
}

pub(crate) fn layers(at: &Path) -> Result<(Vec<Layer>, String), Error> {
  let (answer, text) = exchange(at, Request::Layers)?;

  match answer {
    Answer::Layers(layers) => {
      let observed = layers
        .into_iter()
        .map(|layer| Layer {
          namespace: String::from(layer.namespace),
          address: None,
          x: Some(i64::from(layer.x)),
          y: Some(i64::from(layer.y)),
          width: Some(i64::from(layer.width)),
          height: Some(i64::from(layer.height)),
        })
        .collect();

      Ok((observed, text))
    }
    Answer::Workspaces(_)
    | Answer::Outputs(_)
    | Answer::SessionProtection(_)
    | Answer::Applied => Err(Error::InvalidReply),
  }
}

pub(crate) fn dispatch(at: &Path, action: Action) -> Result<(), Error> {
  let request = match action {
    Action::MoveWorkspace { target, carrying } => {
      let workspace = match target {
        WorkspaceTarget::Number(id) => {
          let narrowed = u32::try_from(id).map_err(|_| Error::InvalidWorkspace)?;
          let number =
            std::num::NonZeroU32::try_from(narrowed).map_err(|_| Error::InvalidWorkspace)?;
          Selector::Number(number.get())
        }
        WorkspaceTarget::Relative(step) => Selector::Relative(format!("{step:+}")),
      };

      match carrying {
        Carrying::None => Request::SwitchWorkspace { workspace },
        Carrying::Window => Request::MoveWindowToWorkspace {
          workspace,
          visit: "switch",
        },
      }
    }
    Action::Focus(direction) => {
      let Ok(direction_2) = Direction::name(direction);
      Request::FocusDirection {
        direction: direction_2,
      }
    }
    Action::Tile(TileChange::Swap(direction)) => {
      let Ok(direction_2) = Direction::name(direction);
      Request::SwapDirection {
        direction: direction_2,
      }
    }
    Action::Tile(TileChange::ToggleSplit) => Request::ToggleSplit,
    Action::CloseWindow => Request::CloseWindow,
    Action::ToggleFullscreen => Request::ToggleFullscreen,
    Action::Tile(TileChange::Resize(_) | TileChange::Place { .. } | TileChange::MoveToRoot) => {
      return Err(Error::Unsupported);
    }
  };
  let (answer, _text) = exchange(at, request)?;

  applied(answer)
}
