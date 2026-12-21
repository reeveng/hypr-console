//! Output layout and workspace placement for the desktop's compositor clients.
//! A display edit holds the same lock that excludes other edits and session snapshots.

use console_core_never::Never;
use console_operating_system_files::transactions::open_user_lock_file;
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
        .filter_map(|client| {
          let Ok(parsed) = crate::parse_window(client);
          let window = parsed?;
          let tags = client
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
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
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped numeric field is a refresh frequency in hertz"
  )
)]
pub struct RefreshHertz(pub f64);

impl fmt::Display for RefreshHertz {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(to)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped field is a dimensionless ratio of physical to logical pixels"
  )
)]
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
    let (width, height) = size.split_once('x').ok_or(InvalidMode)?;
    let wide = width.parse::<i64>().map_err(|_| InvalidMode)?;
    let tall = height.parse::<i64>().map_err(|_| InvalidMode)?;
    let refresh = frequency.parse::<f64>().map_err(|_| InvalidMode)?;

    (wide > 0 && tall > 0 && refresh.is_finite() && refresh > 0.0)
      .then_some(Self {
        size: (wide, tall),
        refresh: RefreshHertz(refresh),
      })
      .ok_or(InvalidMode)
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
      .filter(|output| {
        output.get("disabled").and_then(Value::as_bool) != Some(true)
          && output.get("name").and_then(Value::as_str) != Some("FALLBACK")
      })
      .map(output)
      .collect()
  }

  fn console(at: &Path) -> Result<(Vec<Output>, String), crate::native::Error> {
    crate::native::LocalDatagrams::run(crate::native::output_configurations(at))
  }
}

fn output(value: &Value) -> Result<Output, HyprctlError> {
  let missing = |field| HyprctlError::MissingField(Query::EveryMonitor, field);
  let text = |field| value.get(field).and_then(Value::as_str);
  let integer = |field| value.get(field).and_then(Value::as_i64);
  let number = |field| integer(field).ok_or_else(|| missing(field));
  let decimal = |field| {
    value
      .get(field)
      .and_then(Value::as_f64)
      .ok_or_else(|| missing(field))
  };
  let active = value.get("activeWorkspace").and_then(|workspace| {
    let Ok(parsed) = parse_workspace(workspace);
    parsed
  });
  let id = number("id")?;
  let connector = text("name").ok_or(missing("name"))?;
  let wide = number("width")?;
  let tall = number("height")?;
  let refresh = decimal("refreshRate")?;
  let x = number("x")?;
  let y = number("y")?;
  let scale = decimal("scale")?;
  let transform = number("transform")?;

  Ok(Output {
    id,
    connector: connector.to_owned(),
    make: match text("make") {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => "",
    }
    .to_owned(),
    model: match text("model") {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => "",
    }
    .to_owned(),
    serial: match text("serial") {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => "",
    }
    .to_owned(),
    physical_size_mm: integer("physicalWidth")
      .zip(integer("physicalHeight"))
      .filter(|(physical_width, physical_height)| *physical_width > 0 && *physical_height > 0),
    mode: (wide, tall),
    refresh: RefreshHertz(refresh),
    available_modes: value
      .get("availableModes")
      .and_then(Value::as_array)
      .into_iter()
      .flatten()
      .filter_map(Value::as_str)
      .filter_map(|spelling| match Mode::read(spelling) {
        Ok(mode) => Some(mode),
        Err(InvalidMode) => {
          console_core_logging::debug!("ignoring an invalid mode for {connector}: {spelling:?}");
          None
        }
      })
      .collect(),
    position: (x, y),
    scale: OutputScale(scale),
    transform,
    mirror: text("mirrorOf").and_then(|source| match source.parse() {
      ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
      ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None,
    }),
    active: active.filter(|workspace| !workspace.named.is_empty()),
    focused: match value.get("focused").and_then(Value::as_bool) {
      Some(true) => OutputFocus::Focused,
      Some(false) | None => OutputFocus::Unfocused,
    },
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
        .filter_map(|one| {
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
      let number = id.to_string();
      let named = (id < 0 && !name.is_empty() && name != number).then(|| format!("name:{name}"));

      match named {
        Some(selector) => selector,
        None => number,
      }
    }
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
