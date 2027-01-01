//! Output layout and workspace placement for the desktop's compositor clients.
//! A display edit holds the same lock that excludes other edits and session snapshots.

use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_operating_system::files::transactions::open_user_lock_file;
use serde_json::Value;
use std::cmp::Ordering;
use std::fmt;
use std::fs::{File, TryLockError};
use std::path::Path;

use crate::{
  Effect, HyprctlError, LocalCompositor, Query, Question, Script, Workspace, parse_workspace,
  quote, socket,
};

#[derive(Debug, Clone, Copy)]
pub struct SessionClients;

#[derive(Debug, PartialEq, Eq)]
pub struct SessionClient {
  pub window: crate::Window,
  pub tags: Vec<String>,
}

impl Question for SessionClients {
  const ASKED: Query = Query::Clients;
  type Reply = Vec<SessionClient>;

  fn from_shell(shell: &crate::native::Shell) -> Result<Self::Reply, crate::native::Error> {
    let clients = shell.clients()?;
    Ok(
      clients
        .into_iter()
        .zip(&shell.windows)
        .map(|(window, entry)| SessionClient {
          window,
          tags: entry.tag.iter().cloned().collect(),
        })
        .collect(),
    )
  }

  fn said(value: Value) -> Result<Self::Reply, HyprctlError> {
    let listed = value
      .as_array()
      .ok_or(HyprctlError::MissingField(Query::Clients, "a list"))?;
    Ok(
      listed
        .iter()
        .flat_map(|client| {
          let Ok(parsed) = crate::parse_window(client);
          let window = parsed?;
          let tags = client
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .flat_map(Value::as_str)
            .map(str::to_owned)
            .collect();

          Some(SessionClient { window, tags })
        })
        .collect(),
    )
  }
}

#[derive(Debug, Clone, Copy)]
pub struct Outputs;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefreshHertz(pub f64);

impl fmt::Display for RefreshHertz {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(to)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputScale(pub f64);

impl fmt::Display for OutputScale {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(to)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFocus {
  Focused,
  Unfocused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchUpdate {
  Preserve,
  Rotate,
}

impl From<bool> for TouchUpdate {
  fn from(rotate: bool) -> Self {
    match rotate {
      true => Self::Rotate,
      false => Self::Preserve,
    }
  }
}

impl TouchUpdate {
  pub fn for_transform(connector: &str, previous: i64, next: i64) -> Result<Self, Never> {
    Ok(match ConnectorKind::of(connector) {
      Ok(ConnectorKind::EmbeddedDisplayPort) => Self::from(previous != next),
      Ok(ConnectorKind::OtherPanel | ConnectorKind::External) | Err(InvalidConnector) => {
        Self::Preserve
      }
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorKind {
  EmbeddedDisplayPort,
  OtherPanel,
  External,
}

impl ConnectorKind {
  pub fn of(name: &str) -> Result<Self, InvalidConnector> {
    let port = connector_port(name)?;
    Ok(match port.split_once('-') {
      Some(("eDP", _)) => Self::EmbeddedDisplayPort,
      Some(("LVDS" | "DSI", _)) => Self::OtherPanel,
      Some(_) | None => Self::External,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidConnector;

#[doc = "A connector is a single path component. Secondary DRM cards use the canonical card0: through card63: prefix."]
pub fn check_connector(name: &str) -> Result<(), InvalidConnector> {
  connector_port(name).map(|_| ())
}

fn connector_port(name: &str) -> Result<&str, InvalidConnector> {
  let port = match name.split_once(':') {
    None => name,
    Some((prefix, port)) => {
      let number = prefix.strip_prefix("card").ok_or(InvalidConnector)?;

      match (number.as_bytes(), number.parse::<u8>()) {
        ([b'0'] | [b'1'..=b'9', ..], Ok(0..=63)) => port,
        _ => return Err(InvalidConnector),
      }
    }
  };
  let invalid = port
    .bytes()
    .find(|byte| !matches!(*byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-'));

  match (port, invalid) {
    ("", _) | (_, Some(_)) => Err(InvalidConnector),
    (_, None) => Ok(port),
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Output {
  pub id: i64,
  pub connector: String,
  pub make: String,
  pub model: String,
  pub serial: String,
  pub physical_size_mm: Option<(i64, i64)>,
  pub mode: (i64, i64),
  pub refresh: RefreshHertz,
  pub available_modes: Vec<Mode>,
  pub position: (i64, i64),
  pub scale: OutputScale,
  pub transform: i64,
  pub mirror: Option<i64>,
  pub active: Option<Workspace>,
  pub focused: OutputFocus,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
  pub size: (i64, i64),
  pub refresh: RefreshHertz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeMatch {
  Same,
  Different,
}

impl Mode {
  pub fn read(said: &str) -> Result<Self, InvalidMode> {
    let mode = match said.strip_suffix("Hz") {
      Some(without_units) => without_units,
      None => said,
    };
    let (size, frequency) = mode.split_once('@').ok_or(InvalidMode)?;
    parsed_mode((size, frequency))
  }

  #[must_use]
  pub fn matches(self, other: Self) -> Result<ModeMatch, Never> {
    let difference = (self.refresh.0 - other.refresh.0).abs();

    Ok(
      match (self.size.cmp(&other.size), difference.partial_cmp(&0.0051)) {
        (Ordering::Equal, Some(Ordering::Less)) => ModeMatch::Same,
        (Ordering::Less | Ordering::Greater, _)
        | (_, Some(Ordering::Equal | Ordering::Greater) | None) => ModeMatch::Different,
      },
    )
  }
}

fn parsed_mode((size, frequency): (&str, &str)) -> Result<Mode, InvalidMode> {
  let (width, height) = size.split_once('x').ok_or(InvalidMode)?;
  let wide = width.parse::<i64>().map_err(|_| InvalidMode)?;
  let tall = height.parse::<i64>().map_err(|_| InvalidMode)?;
  let refresh = frequency.parse::<f64>().map_err(|_| InvalidMode)?;
  ranged_mode(Mode {
    size: (wide, tall),
    refresh: RefreshHertz(refresh),
  })
}

fn ranged_mode(mode: Mode) -> Result<Mode, InvalidMode> {
  let (wide, tall) = mode.size;
  let RefreshHertz(refresh) = mode.refresh;

  let equality = match Equality::from(wide > 0) {
    Equality::Equal => match Equality::from(tall > 0) {
      Equality::Equal => match Equality::from(refresh.is_finite()) {
        Equality::Equal => Equality::from(refresh > 0.0),
        Equality::Unequal => Equality::Unequal,
      },
      Equality::Unequal => Equality::Unequal,
    },
    Equality::Unequal => Equality::Unequal,
  };

  ranged_mode_with_equality(mode, equality)
}

fn ranged_mode_with_equality(mode: Mode, equality: Equality) -> Result<Mode, InvalidMode> {
  match equality {
    Equality::Equal => Ok(mode),
    Equality::Unequal => Err(InvalidMode),
  }
}

impl std::fmt::Display for Mode {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let (wide, tall) = self.size;
    write!(to, "{wide}x{tall}@{}", self.refresh)
  }
}

impl OutputRule<'_> {
  #[must_use]
  pub fn matches_mode_and_scale(
    self,
    mode: Mode,
    scale: OutputScale,
  ) -> Result<ModeMatch, Never> {
    let Ok(agreement) = mode.matches(Mode {
      size: self.mode,
      refresh: self.refresh,
    });
    let difference = (self.scale.0 - scale.0).abs();
    Ok(match (agreement, difference.partial_cmp(&0.0001)) {
      (ModeMatch::Same, Some(Ordering::Less)) => ModeMatch::Same,
      (ModeMatch::Different, _)
      | (ModeMatch::Same, Some(Ordering::Equal | Ordering::Greater) | None) => {
        ModeMatch::Different
      }
    })
  }
}

impl Output {
  #[must_use]
  pub fn current_mode(&self) -> Result<Mode, Never> {
    Ok(Mode {
      size: self.mode,
      refresh: self.refresh,
    })
  }

  #[must_use]
  pub fn rule<'a>(&'a self, outputs: &'a [Self]) -> Result<OutputRule<'a>, Never> {
    let source = outputs.iter().find(|other| Some(other.id) == self.mirror);
    Ok(OutputRule {
      connector: &self.connector,
      mode: self.mode,
      refresh: self.refresh,
      position: source.map_or(self.position, |other| other.position),
      scale: self.scale,
      transform: self.transform,
      mirror: source.map(|other| other.connector.as_str()),
      touch: TouchUpdate::Preserve,
    })
  }
}

pub trait DisplayLock: socket::Connection {
  fn try_lock_display(&mut self, at: &Path) -> Result<Option<File>, std::io::Error>;
}

impl DisplayLock for LocalCompositor {
  fn try_lock_display(&mut self, at: &Path) -> Result<Option<File>, std::io::Error> {
    lock_display(at)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn try_edit<DisplayService: DisplayLock>()
-> impl Effect<Option<File>, std::io::Error, DisplayService> {
  |display: &mut DisplayService| {
    let Ok(native) = display.native_control();
    let lock = match native {
      Some(control) => control.with_extension("display.lock"),
      None => {
        let endpoint = socket::socket(socket::Socket::Requests)
          .run(display)
          .map_err(|fault| std::io::Error::new(std::io::ErrorKind::NotFound, fault))?;
        endpoint.with_file_name("console-display.lock")
      }
    };

    display.try_lock_display(&lock)
  }
}

fn lock_display(at: &Path) -> Result<Option<File>, std::io::Error> {
  let lock = open_user_lock_file(at)?;

  match lock.try_lock() {
    Ok(()) => Ok(Some(lock)),
    Err(TryLockError::WouldBlock) => Ok(None),
    Err(TryLockError::Error(fault)) => Err(fault),
  }
}

impl Question for Outputs {
  const ASKED: Query = Query::EveryMonitor;
  type Reply = Vec<Output>;

  fn from_shell(shell: &crate::native::Shell) -> Result<Self::Reply, crate::native::Error> {
    shell.displays()
  }

  fn said(value: Value) -> Result<Vec<Output>, HyprctlError> {
    let listed = value
      .as_array()
      .ok_or(HyprctlError::MissingField(Query::EveryMonitor, "a list"))?;
    listed
      .iter()
      .reject(|output| {
        matches!(
          (
            output.get("disabled").and_then(Value::as_bool),
            output.get("name").and_then(Value::as_str)
          ),
          (Some(true), _) | (_, Some("FALLBACK"))
        )
      })
      .map(output)
      .collect()
  }

  fn console(at: &Path) -> Result<(Vec<Output>, String), crate::native::Error> {
    crate::native::LocalDatagrams::run(crate::native::output_configurations(at))
  }
}

fn output(value: &Value) -> Result<Output, HyprctlError> {
  let measured = measured_output(value)?;
  let Ok(built) = built_output(value, measured);

  Ok(built)
}

struct MeasuredOutput {
  id: i64,
  connector: String,
  wide: i64,
  tall: i64,
  refresh: RefreshHertz,
  x: i64,
  y: i64,
  scale: OutputScale,
  transform: i64,
}

fn measured_output(value: &Value) -> Result<MeasuredOutput, HyprctlError> {
  let id = output_number(value, "id")?;
  let connector = output_text(value, "name")?;
  let sized = sized_output(value)?;
  let place = placed_output(value)?;

  Ok(MeasuredOutput {
    id,
    connector,
    wide: sized.0,
    tall: sized.1,
    refresh: RefreshHertz(sized.2),
    x: place.0,
    y: place.1,
    scale: OutputScale(place.2),
    transform: place.3,
  })
}

fn sized_output(value: &Value) -> Result<(i64, i64, f64), HyprctlError> {
  let wide = output_number(value, "width")?;
  let tall = output_number(value, "height")?;
  let refresh = output_decimal(value, "refreshRate")?;

  Ok((wide, tall, refresh))
}

fn placed_output(value: &Value) -> Result<(i64, i64, f64, i64), HyprctlError> {
  let x = output_number(value, "x")?;
  let y = output_number(value, "y")?;
  let scale = output_decimal(value, "scale")?;
  let transform = output_number(value, "transform")?;

  Ok((x, y, scale, transform))
}

fn output_number(value: &Value, field: &'static str) -> Result<i64, HyprctlError> {
  value
    .get(field)
    .and_then(Value::as_i64)
    .ok_or(HyprctlError::MissingField(Query::EveryMonitor, field))
}

fn output_decimal(value: &Value, field: &'static str) -> Result<f64, HyprctlError> {
  value
    .get(field)
    .and_then(Value::as_f64)
    .ok_or(HyprctlError::MissingField(Query::EveryMonitor, field))
}

fn output_text(value: &Value, field: &'static str) -> Result<String, HyprctlError> {
  let text = value
    .get(field)
    .and_then(Value::as_str)
    .ok_or(HyprctlError::MissingField(Query::EveryMonitor, field))?;

  Ok(text.to_owned())
}

fn built_output(value: &Value, measured: MeasuredOutput) -> Result<Output, Never> {
  let Ok(make) = output_or_empty(value, "make");
  let Ok(model) = output_or_empty(value, "model");
  let Ok(serial) = output_or_empty(value, "serial");
  let Ok(available_modes) = output_modes(value, &measured.connector);
  let Ok(focused) = output_focus(value);
  let Ok(active) = output_active(value);

  Ok(Output {
    id: measured.id,
    connector: measured.connector,
    make,
    model,
    serial,
    physical_size_mm: {
      let Ok(size) = physical_size(value);

      size
    },
    mode: (measured.wide, measured.tall),
    refresh: measured.refresh,
    available_modes,
    position: (measured.x, measured.y),
    scale: measured.scale,
    transform: measured.transform,
    mirror: {
      let Ok(mirror) = output_mirror(value);

      mirror
    },
    active,
    focused,
  })
}

fn output_or_empty(value: &Value, field: &str) -> Result<String, Never> {
  Ok(match value.get(field).and_then(Value::as_str) {
    Some(present) => present.to_owned(),
    None => String::new(),
  })
}

fn physical_size(value: &Value) -> Result<Option<(i64, i64)>, Never> {
  Ok(
    value
      .get("physicalWidth")
      .and_then(Value::as_i64)
      .zip(value.get("physicalHeight").and_then(Value::as_i64))
      .reject(|(physical_width, physical_height)| {
        [&(*physical_width), &(*physical_height)].contains(&&0)
      }),
  )
}

fn output_modes(value: &Value, connector: &str) -> Result<Vec<Mode>, Never> {
  Ok(
    value
      .get("availableModes")
      .and_then(Value::as_array)
      .into_iter()
      .flatten()
      .flat_map(Value::as_str)
      .flat_map(|spelling| match Mode::read(spelling) {
        Ok(mode) => Some(mode),
        Err(InvalidMode) => {
          console_core_logging::debug!("ignoring an invalid mode for {connector}: {spelling:?}");

          None
        }
      })
      .collect(),
  )
}

fn output_mirror(value: &Value) -> Result<Option<i64>, Never> {
  Ok(
    value
      .get("mirrorOf")
      .and_then(Value::as_str)
      .and_then(|source| match source.parse() {
        Ok(value_) => Some(value_),
        Err(_invalid_integer) => None,
      }),
  )
}

fn output_active(value: &Value) -> Result<Option<Workspace>, Never> {
  let active = value.get("activeWorkspace").and_then(|workspace| {
    let Ok(parsed) = parse_workspace(workspace);
    parsed
  });

  Ok(active.reject(|workspace| workspace.named.is_empty()))
}

fn output_focus(value: &Value) -> Result<OutputFocus, Never> {
  Ok(match value.get("focused").and_then(Value::as_bool) {
    Some(true) => OutputFocus::Focused,
    Some(false) | None => OutputFocus::Unfocused,
  })
}

#[derive(Debug, Clone, Copy)]
pub struct WorkspaceLocations;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLocation {
  pub workspace: Workspace,
  pub connector: String,
  pub layout: Option<String>,
}

impl Question for WorkspaceLocations {
  const ASKED: Query = Query::Workspaces;
  type Reply = Vec<WorkspaceLocation>;

  fn from_shell(shell: &crate::native::Shell) -> Result<Self::Reply, crate::native::Error> {
    shell.locations()
  }

  fn said(value: Value) -> Result<Vec<WorkspaceLocation>, HyprctlError> {
    let listed = value
      .as_array()
      .ok_or(HyprctlError::MissingField(Query::Workspaces, "a list"))?;

    Ok(
      listed
        .iter()
        .flat_map(|one| {
          let Ok(parsed) = parse_workspace(one);
          let workspace = parsed?;
          let connector = one.get("monitor").and_then(Value::as_str)?;

          Some(WorkspaceLocation {
            workspace,
            connector: connector.to_owned(),
            layout: one
              .get("tiledLayout")
              .and_then(Value::as_str)
              .map(str::to_owned),
          })
        })
        .collect(),
    )
  }
}

#[must_use]
pub fn workspace_selector(id: i64, name: &str) -> Result<String, Never> {
  let Ok(kind) = crate::WorkspaceKind::of(name);

  Ok(match kind {
    crate::WorkspaceKind::Special => name.to_owned(),
    crate::WorkspaceKind::Regular => {
      let Ok(selector) = regular_selector(id, name);

      selector
    }
  })
}

fn regular_selector(id: i64, name: &str) -> Result<String, Never> {
  let number = id.to_string();
  let named = matches!((id, name.len(), name != number), (..0, 1.., true));

  Ok(match Equality::from(named) {
    Equality::Equal => format!("name:{name}"),
    Equality::Unequal => number,
  })
}

#[derive(Debug, Clone, Copy)]
pub struct OutputRule<'a> {
  pub connector: &'a str,
  pub mode: (i64, i64),
  pub refresh: RefreshHertz,
  pub position: (i64, i64),
  pub scale: OutputScale,
  pub transform: i64,
  pub mirror: Option<&'a str>,
  pub touch: TouchUpdate,
}

#[derive(Debug)]
pub enum ConfigureOutputError {
  Console(crate::native::Error),
  Hyprland(String),
}

impl fmt::Display for ConfigureOutputError {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Console(fault) => fault.fmt(output),
      Self::Hyprland(message) => message.fmt(output),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn configure_output<'rule, Connection: socket::Connection>(
  rule: OutputRule<'rule>,
  identifier: i64,
) -> impl Effect<OutputRule<'rule>, ConfigureOutputError, Connection> {
  move |connection: &mut Connection| {
    let Ok(control) = connection.native_control();

    match control {
      Some(endpoint) => {
        let scale = crate::native::LocalDatagrams::run(crate::native::configure_output(
          &endpoint, identifier, rule,
        ))
        .map_err(ConfigureOutputError::Console)?;
        Ok(OutputRule { scale, ..rule })
      }
      None => {
        let Ok(script) = configure_outputs(&[rule]);
        let Ok(result) = script.run().run(connection);

        match result {
          crate::DispatchResult::Success => Ok(rule),
          crate::DispatchResult::Failure(message) => Err(ConfigureOutputError::Hyprland(message)),
        }
      }
    }
  }
}

pub fn configure_outputs(rules: &[OutputRule<'_>]) -> Result<Script, Never> {
  let mut lines: Vec<_> = rules
    .iter()
    .map(|rule| {
      let Ok(output) = quote(rule.connector);
      let Ok(mirror) = quote(match rule.mirror {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => "",
      });
      let (wide, tall) = rule.mode;
      let (x, y) = rule.position;
      let refresh = rule.refresh;
      let scale = rule.scale;
      let transform = rule.transform;

      format!(
        r#"hl.monitor({{ output = {output}, mode = "{wide}x{tall}@{refresh}", position = "{x}x{y}", scale = {scale}, transform = {transform}, mirror = {mirror} }})"#
      )
    })
    .collect();

  match rules.iter().find(|rule| rule.touch == TouchUpdate::Rotate) {
    Some(panel) => {
      let Ok(touch) = crate::lua::touch_transform(panel.connector, panel.transform);

      lines.push(touch);
    }
    ::core::option::Option::None => {}
  }

  Script::from_lua(lines.join(" "))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_secondary_card_can_qualify_a_connector() {
    for name in ["DP-1", "card0:eDP-1", "card2:DP-1", "card63:HDMI-A-1"] {
      assert_eq!(check_connector(name), Ok(()), "{name}");
    }

    for name in [
      "",
      "card:DP-1",
      "card02:DP-1",
      "card64:DP-1",
      "card+1:DP-1",
      "card2:",
      "other:DP-1",
      "card2:DP:1",
      "card2:../DP-1",
      "card2:DP/1",
      r"card2:DP-1\x",
      "card2:DP-1\n",
    ] {
      assert_eq!(check_connector(name), Err(InvalidConnector), "{name:?}");
      assert_eq!(ConnectorKind::of(name), Err(InvalidConnector), "{name:?}");
    }
  }

  #[test]
  fn confirmation_tolerates_rounding_but_requires_mode_and_scale() {
    let desired = OutputRule {
      connector: "DP-1",
      mode: (1920, 1080),
      refresh: RefreshHertz(60.0),
      scale: OutputScale(1.25),
      position: (0, 0),
      transform: 0,
      mirror: None,
      touch: TouchUpdate::Preserve,
    };
    let observed = Mode {
      size: desired.mode,
      refresh: RefreshHertz(59.995),
    };
    assert_eq!(
      desired.matches_mode_and_scale(observed, OutputScale(1.25001)),
      Ok(ModeMatch::Same)
    );
    assert_eq!(
      desired.matches_mode_and_scale(observed, OutputScale(1.0)),
      Ok(ModeMatch::Different)
    );
    let slower = Mode {
      refresh: RefreshHertz(59.99),
      ..observed
    };
    assert_eq!(
      desired.matches_mode_and_scale(slower, desired.scale),
      Ok(ModeMatch::Different)
    );
  }
}
