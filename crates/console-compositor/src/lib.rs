//! What the compositor is asked, and what its answers mean.
//!
//! The program is `console_core_external_programs::Program::Hyprctl`, and that
//! was the only part of this anyone owned. What came back was read wherever
//! it landed: the home screen and the wallpaper each counted the windows on
//! the workspace in front, the nested desktop read the monitors wherever it
//! needed them, and the settings panel went looking for `"scale"` in the text
//! with `find` and took the digits after the colon -- a reading that takes the
//! first scale the answer happens to spell, whatever it belongs to.
//!
//! They did not agree about failure either. A compositor that would not answer
//! was an empty string in one place, which reads on as a desktop with no
//! screens and nothing on it; a line on stderr in another; the covered-up
//! answer in a third, which is the right one where the wallpaper is asking and
//! is not an answer anyone else should be given. So asking is one function
//! here and it says how it failed, and what to do about a compositor that has
//! gone quiet is left to the crate that knows what it was going to do with the
//! answer.
//!
//! The questions keep hyprctl's own words -- `layers`, `activeworkspace`,
//! `monitors`, `clients` -- because they are hyprctl's, and a question spelled
//! some other way here would be a second name for a thing that already has
//! one. The answers are handed back in this desktop's words, which is what the
//! crate is for.
//!
//! Each question is its own type, and what it is answered with is that type's
//! own: `ask(Layers)` is a list of layers. It used to be one `Answer` enum for
//! every question, so a caller that had asked for the layers matched every
//! other kind of answer to refuse it -- a dozen crates writing an arm for
//! something that could not happen, some quietly reading it as an empty desktop
//! and some as a fault, and none of them able to be told apart from a real
//! refusal. The only way to fail now is the compositor not answering.
//! [`ask_recorded`] also lets the caller keep the validated reply text.
//!
//! What is not here is which surfaces belong to the system, which namespace the home
//! screen draws under, and what a window on the workspace in front means for
//! the wallpaper. This crate walks the shape of an answer;
//! `console-onscreen` spells this desktop's words over the walk.
//!
//! ## What a lua config changes about hyprctl
//!
//! This desktop's compositor is configured in `hyprland.lua`, and that is not
//! a spelling of the same file: it swaps the parser, and two of hyprctl's
//! verbs go with it. `hyprctl keyword` answers *keyword can't work with
//! non-legacy parsers* and **exits zero**, so a caller reading the status
//! reads a setting that was never made; `hyprctl dispatch` wraps whatever it
//! is handed in `hl.dispatch(...)`, so a dispatcher named in hyprctl's own
//! words is lua that does not parse. Both were written here against the
//! legacy parser and both were quiet about it -- the binds this desktop hands
//! over were refused for as long as the lua config has existed, and nothing
//! said so, because a refusal that exits zero and never says *error* is
//! indistinguishable from being taken.
//!
//! So a keyword is `hl.config` or `hl.device` through [`Request::Script`], a
//! dispatcher is the `hl.dsp.*` object [`Request::Dispatch`] already wraps,
//! and the two verbs that are hyprctl's own rather than the config's --
//! `switchxkblayout` among them -- are called as themselves, with no verb in
//! front. [`DispatchResult::Failure`] now knows that sentence by heart,
//! because the one thing worse than a compositor that will not take something
//! is one that says so where no one is looking.
//!
//! Which is also why [`onto`] is here rather than written out wherever a
//! workspace is asked for. The daemon, the two test stages and the bar each
//! spelled that dispatcher themselves, and the bar spelled it in hyprctl's own
//! words: `dispatch workspace 2` reaches a lua config as
//! `hl.dispatch(workspace 2)`, which is a syntax error, so a tap on a
//! workspace along the bar did nothing at all and said so nowhere.
//!
//! `stirred` is the same crate's other half: what the compositor says when
//! no one asked it anything. Four crates were reading those lines by the words
//! Hyprland spells them with, and two of the four lists had already drifted
//! apart, which is what a literal in two places does when no one has decided
//! twice.

#![forbid(unsafe_code)]

use std::fmt;
use std::process::Command;

pub use console_core_effect::portable::Effect;
use console_core_external_programs::Programs;
#[cfg(test)]
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_places::Locations;
use console_core_text_encodings::decode;
use console_core_words::Words;

mod answer;
mod batch;
pub mod desktop_visibility;

pub mod events {
  pub use console_compositor_events::*;
}

pub mod input_preferences;
pub mod lua;
pub mod native;
mod operation;
pub mod quick_workspace;
pub mod session;
pub mod setup;
pub mod socket;
pub mod theme_borders;

#[cfg(feature = "toplevel-mapping")]
pub mod thumbnails {
  pub use console_operating_system::wayland::thumbnails::{Capture, Unpictured, take};
}

mod tile_position;
pub mod workspace_snapshot;

pub use batch::ask_together;

pub type BatchError = batch::Error;

pub use lua::{
  BindingFlag, Coordinates, FullscreenMode, LaunchRules, MonitorRule, WindowChange, quote,
};
pub use operation::{Binding, BindingAction, Operation, Script, WindowToggle, launch, unbind};
pub use socket::LocalCompositor;

#[cfg(kani)]
#[path = "../proofs/click_routing.rs"]
mod click_routing;

#[cfg(kani)]
#[path = "../proofs/screenshot_selection.rs"]
mod screenshot_selection;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Query {
  #[words(about = "whether the session is locked")]
  Locked,
  #[words(about = "what is on the screen")]
  Layers,
  #[words(about = "the workspace in front")]
  ActiveWorkspace,
  #[words(about = "the window in front")]
  ActiveWindow,
  #[words(about = "the workspaces there are")]
  Workspaces,
  #[words(about = "what the screens are")]
  Monitors,
  #[words(about = "every screen it has")]
  EveryMonitor,
  #[words(about = "the windows that are open")]
  Clients,
  #[words(about = "what is plugged in")]
  Devices,
  #[words(about = "the keys it is holding")]
  Binds,
}

impl Query {
  pub fn words(self) -> Result<&'static [&'static str], Never> {
    Ok(match self {
      Query::Locked => &["locked", "-j"],
      Query::Layers => &["layers", "-j"],
      Query::ActiveWorkspace => &["activeworkspace", "-j"],
      Query::ActiveWindow => &["activewindow", "-j"],
      Query::Workspaces => &["workspaces", "-j"],
      Query::Monitors => &["monitors", "-j"],
      Query::EveryMonitor => &["monitors", "all", "-j"],
      Query::Clients => &["clients", "-j"],
      Query::Devices => &["devices", "-j"],
      Query::Binds => &["binds", "-j"],
    })
  }

  pub fn line(self) -> Result<String, Never> {
    let Ok(words) = self.words();
    let asked = match words {
      [command @ .., JSON] => command,
      other => other,
    };

    Ok(format!("j/{}", asked.join(" ")))
  }
}

const JSON: &str = "-j";

#[derive(Debug)]
pub enum HyprctlError {
  Spawn(Query, std::io::Error),
  Socket(Query, socket::SocketError),
  Failed(Query, String),
  Parse(Query, serde_json::Error),
  Json(serde_json::Error),
  MissingField(Query, &'static str),
  Console(Query, native::Error),
}

impl fmt::Display for HyprctlError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      HyprctlError::Spawn(query, fault) => fmt_spawn(*query, fault, to),
      HyprctlError::Socket(query, fault) => fmt_socket(*query, fault, to),
      HyprctlError::Failed(query, value) => fmt_failed(*query, value, to),
      HyprctlError::Parse(query, fault) => fmt_parse(*query, fault, to),
      HyprctlError::Json(inner) => write!(to, "reading what hyprctl said: {inner}"),
      HyprctlError::MissingField(query, field) => fmt_missing(*query, field, to),
      HyprctlError::Console(query, inner) => fmt_console(*query, inner, to),
    }
  }
}

impl std::error::Error for HyprctlError {}

fn fmt_spawn(query: Query, fault: &std::io::Error, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "asking hyprctl {about}: {fault}")
}

fn fmt_socket(
  query: Query,
  fault: &socket::SocketError,
  to: &mut fmt::Formatter<'_>,
) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "asking the compositor {about}: {fault}")
}

fn fmt_failed(query: Query, value: &str, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "hyprctl would not say {about}: {value}")
}

fn fmt_parse(
  query: Query,
  fault: &serde_json::Error,
  to: &mut fmt::Formatter<'_>,
) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "reading hyprctl's answer about {about}: {fault}")
}

fn fmt_missing(query: Query, field: &str, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "hyprctl's answer about {about} missing field {field}")
}

fn fmt_console(query: Query, fault: &native::Error, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  let Ok(about) = query.about();

  write!(to, "asking Console compositor {about}: {fault}")
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the input rule checks serde before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the versioned event client limits the complete snapshot frame before deserializing this record"
)]
pub struct Workspace {
  pub id: i64,
  pub named: String,
  pub windows: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceKind {
  Regular,
  Special,
}

impl WorkspaceKind {
  pub fn of(name: &str) -> Result<Self, Never> {
    Ok(match name.split(':').next() {
      Some("special") => Self::Special,
      Some(_) | None => Self::Regular,
    })
  }
}

pub trait Question: Copy {
  const ASKED: Query;

  type Reply;

  fn said(value: serde_json::Value) -> Result<Self::Reply, HyprctlError>;

  fn console(at: &std::path::Path) -> Result<(Self::Reply, String), native::Error> {
    let (shell, text) = native::snapshot(at)?;
    let value = Self::from_shell(&shell)?;
    Ok((value, text))
  }

  fn from_shell(_shell: &native::Shell) -> Result<Self::Reply, native::Error> {
    Err(native::Error::Unsupported)
  }
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one row pairs each of the nine question types with its reply and parser. The macro supplies the marker type and Question implementation for each row"
  )
)]
macro_rules! questions {
    ($($question:ident => $said:ty, $parse:ident $(, $console:ident)?;)*) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $question;

            impl Question for $question {
                const ASKED: Query = Query::$question;

                type Reply = $said;

                fn said(value: serde_json::Value) -> Result<$said, HyprctlError> {
                    $parse(value)
                }

                $(
                    fn from_shell(shell: &native::Shell) -> Result<$said, native::Error> {
                        shell.$console()
                    }
                )?
            }
        )*
    };
}

questions! {
    Layers => Vec<Layer>, parse_layers, layers;
    ActiveWorkspace => Option<Workspace>, parse_active_workspace, active_workspace;
    ActiveWindow => Option<Window>, parse_active_window, active_window;
    Workspaces => Vec<Workspace>, parse_workspaces, workspaces;
    Monitors => Vec<Monitor>, parse_monitors, outputs;
    EveryMonitor => Vec<Monitor>, parse_monitors, outputs;
    Clients => Vec<Window>, parse_clients, clients;
    Devices => Vec<Keyboard>, parse_devices, devices;
    Binds => Vec<BoundKey>, parse_binds, binds;
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask<RequestedQuestion: Question, CompositorConnection: socket::Connection>(
  question: RequestedQuestion,
) -> impl Effect<RequestedQuestion::Reply, HyprctlError, CompositorConnection> {
  ask_recorded(question, |_answer| {})
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask_recorded<RequestedQuestion: Question, CompositorConnection: socket::Connection>(
  question: RequestedQuestion,
  record: impl FnOnce(&str),
) -> impl Effect<RequestedQuestion::Reply, HyprctlError, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(native) = connection.native_control();

    match native {
      Some(at) => {
        let answered = RequestedQuestion::console(&at)
          .map_err(|fault| HyprctlError::Console(RequestedQuestion::ASKED, fault))?;
        let (reply, text) = answered;
        record(&text);

        return Ok(reply);
      }
      None => {}
    }

    let at = socket::socket(socket::Socket::Requests)
      .run(connection)
      .map_err(|why| {
        HyprctlError::Socket(RequestedQuestion::ASKED, socket::SocketError::Unplaced(why))
      })?;

    ask_recorded_at(&at, question, record, connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask_at<RequestedQuestion: Question, CompositorConnection: socket::Connection>(
  at: &std::path::Path,
  question: RequestedQuestion,
) -> impl Effect<RequestedQuestion::Reply, HyprctlError, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    ask_recorded_at(at, question, |_answer| {}, connection)
  }
}

fn ask_recorded_at<Q: Question>(
  at: &std::path::Path,
  _question: Q,
  record: impl FnOnce(&str),
  connection: &mut impl socket::Connection,
) -> Result<Q::Reply, HyprctlError> {
  let Ok(line) = Q::ASKED.line();
  let printed = socket::send_at(at, &line)
    .run(connection)
    .map_err(|fault| HyprctlError::Socket(Q::ASKED, fault))?;
  let Ok(said) = answer::text(&printed);
  let value: serde_json::Value =
    read_json(&said).map_err(|fault| HyprctlError::Parse(Q::ASKED, fault))?;

  let reply = Q::said(value)?;
  record(&said);

  Ok(reply)
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask_with<RequestedQuestion: Question, ProgramService: Programs>(
  command: Command,
  _question: RequestedQuestion,
) -> impl Effect<RequestedQuestion::Reply, HyprctlError, ProgramService> {
  move |programs: &mut ProgramService| {
    let printed = query_output(command, RequestedQuestion::ASKED, programs)?;
    let Ok(said) = answer::text(&printed);
    let value: serde_json::Value =
      read_json(&said).map_err(|fault| HyprctlError::Parse(RequestedQuestion::ASKED, fault))?;

    RequestedQuestion::said(value)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn query_live_text<ProgramService: Programs>(
  query: Query,
) -> impl Effect<String, HyprctlError, ProgramService> {
  let Ok(command) = console_core_external_programs::Program::Hyprctl.command();

  query_text(command, query)
}

#[must_use = "this effect does nothing until it is run"]
pub fn query_text<ProgramService: Programs>(
  command: Command,
  query: Query,
) -> impl Effect<String, HyprctlError, ProgramService> {
  move |programs: &mut ProgramService| {
    let printed = query_output(command, query, programs)?;
    let Ok(said) = answer::text(&printed);

    Ok(said.into_owned())
  }
}

fn query_output(
  mut command: Command,
  query: Query,
  programs: &mut impl Programs,
) -> Result<Vec<u8>, HyprctlError> {
  let Ok(words) = query.words();

  let output = programs
    .capture(command.args(words))
    .map_err(|fault| HyprctlError::Spawn(query, fault))?;

  match output.status.code() {
    Some(0) => Ok(output.stdout),
    Some(_) | None => {
      let Ok(complaint) = decode(&output.stderr);

      Err(HyprctlError::Failed(
        query,
        complaint.text.trim().to_string(),
      ))
    }
  }
}

pub fn read<Q: Question>(_question: Q, text: &str) -> Result<Q::Reply, HyprctlError> {
  let value: serde_json::Value = read_json(text).map_err(HyprctlError::Json)?;

  Q::said(value)
}

pub fn said_of<Q: Question>(
  _question: Q,
  value: serde_json::Value,
) -> Result<Q::Reply, HyprctlError> {
  Q::said(value)
}

pub fn read_value(text: &str) -> Result<serde_json::Value, HyprctlError> {
  read_json(text).map_err(HyprctlError::Json)
}

#[cfg_attr(
  dylint_lib = "explicit098_no_walked_json",
  expect(
    explicit098_no_walked_json,
    reason = "Question is public and each implementation validates its own reply shape; the separate read_value API also supports callers that choose the question later"
  )
)]
fn read_json(text: &str) -> Result<serde_json::Value, serde_json::Error> {
  serde_json::from_str(text)
}

fn parse_layers(value: serde_json::Value) -> Result<Vec<Layer>, HyprctlError> {
  let screens = match value.as_object() {
    Some(screens) => screens,
    None => return Err(HyprctlError::MissingField(Query::Layers, "a screen")),
  };

  let layers = screens
    .values()
    .flat_map(|screen| screen.get("levels").and_then(serde_json::Value::as_object))
    .flat_map(serde_json::Map::values)
    .flat_map(serde_json::Value::as_array)
    .flatten()
    .flat_map(|one| {
      let Ok(layer) = parse_layer(one);

      layer
    })
    .collect();

  Ok(layers)
}

fn parse_layer(value: &serde_json::Value) -> Result<Option<Layer>, Never> {
  let namespace = match value.get("namespace").and_then(serde_json::Value::as_str) {
    Some(namespace) => namespace.to_string(),
    None => return Ok(None),
  };

  let address = value
    .get("address")
    .and_then(serde_json::Value::as_str)
    .map(str::to_string);
  let x = value.get("x").and_then(serde_json::Value::as_i64);
  let y = value.get("y").and_then(serde_json::Value::as_i64);
  let width = value.get("w").and_then(serde_json::Value::as_i64);
  let height = value.get("h").and_then(serde_json::Value::as_i64);

  Ok(Some(Layer {
    namespace,
    address,
    x,
    y,
    width,
    height,
  }))
}

fn parse_active_workspace(value: serde_json::Value) -> Result<Option<Workspace>, HyprctlError> {
  match value.get("id").and_then(serde_json::Value::as_i64) {
    Some(_named_below) => {}
    None => return Err(HyprctlError::MissingField(Query::ActiveWorkspace, "id")),
  }

  let Ok(workspace) = parse_workspace(&value);

  Ok(workspace)
}

fn parse_active_window(value: serde_json::Value) -> Result<Option<Window>, HyprctlError> {
  let Ok(window) = parse_window(&value);

  Ok(window)
}

fn parse_workspaces(value: serde_json::Value) -> Result<Vec<Workspace>, HyprctlError> {
  let listed = match value.as_array() {
    Some(listed) => listed,
    None => return Err(HyprctlError::MissingField(Query::Workspaces, "a list")),
  };

  let mut found: Vec<Workspace> = listed
    .iter()
    .flat_map(|one| {
      let Ok(workspace) = parse_workspace(one);

      workspace
    })
    .collect();

  found.sort_by_key(|one| one.id);

  Ok(found)
}

fn parse_workspace(value: &serde_json::Value) -> Result<Option<Workspace>, Never> {
  let id = match value.get("id").and_then(serde_json::Value::as_i64) {
    Some(id) => id,
    None => return Ok(None),
  };

  let windows = value.get("windows").and_then(serde_json::Value::as_i64);

  let named = match value.get("name").and_then(serde_json::Value::as_str) {
    Some(named) => named.to_string(),
    None => id.to_string(),
  };

  Ok(Some(Workspace { id, named, windows }))
}

fn parse_monitors(value: serde_json::Value) -> Result<Vec<Monitor>, HyprctlError> {
  let listed = match value.as_array() {
    Some(listed) => listed,
    None => return Err(HyprctlError::MissingField(Query::Monitors, "a list")),
  };

  let mut monitors = Vec::new();

  for monitor in listed {
    let named = match monitor.get("name").and_then(serde_json::Value::as_str) {
      Some(named) => named.to_string(),
      None => return Err(HyprctlError::MissingField(Query::Monitors, "name")),
    };

    let wide = monitor.get("width").and_then(serde_json::Value::as_i64);
    let tall = monitor.get("height").and_then(serde_json::Value::as_i64);
    let scale = monitor.get("scale").and_then(serde_json::Value::as_f64);
    let refresh = monitor
      .get("refreshRate")
      .and_then(serde_json::Value::as_f64);
    let transform = monitor.get("transform").and_then(serde_json::Value::as_i64);

    monitors.push(Monitor {
      named,
      size: wide.zip(tall),
      scale,
      refresh,
      transform,
    });
  }

  Ok(monitors)
}

fn parse_clients(value: serde_json::Value) -> Result<Vec<Window>, HyprctlError> {
  let listed = match value.as_array() {
    Some(listed) => listed,
    None => return Err(HyprctlError::MissingField(Query::Clients, "a list")),
  };

  Ok(
    listed
      .iter()
      .flat_map(|one| {
        let Ok(window) = parse_window(one);

        window
      })
      .collect(),
  )
}

fn parse_window(window: &serde_json::Value) -> Result<Option<Window>, Never> {
  let address = match window.get("address").and_then(serde_json::Value::as_str) {
    Some(address) => address.to_string(),
    None => return Ok(None),
  };

  let Ok(parsed) = parsed_window(window, address);

  Ok(Some(parsed))
}

fn parsed_window(window: &serde_json::Value, address: String) -> Result<Window, Never> {
  let Ok(title) = string_or_empty(window, "title");
  let Ok(first_class) = string_or_empty(window, "initialClass");
  let Ok(first_title) = string_or_empty(window, "initialTitle");
  let workspace = window.get("workspace");
  let Ok(workspace_id) = parsed_workspace_id(workspace);
  let Ok(workspace_named) = parsed_workspace_name(workspace, workspace_id);
  let Ok(place) = parsed_place(window);
  let Ok(floating) = parsed_floating(window);
  let Ok(pinned) = parsed_pinned(window);
  let Ok(filling) = parsed_filling(window);
  let Ok(pid) = parsed_pid(window);

  Ok(Window {
    address,
    title,
    first_class,
    first_title,
    workspace: workspace_id,
    workspace_named,
    monitor: window.get("monitor").and_then(serde_json::Value::as_i64),
    floating,
    pinned,
    filling,
    at: place.0,
    size: place.1,
    pid,
  })
}

fn parsed_workspace_id(workspace: Option<&serde_json::Value>) -> Result<i64, Never> {
  Ok(
    match workspace
      .and_then(|one| one.get("id"))
      .and_then(serde_json::Value::as_i64)
    {
      Some(id) => id,
      None => NO_WORKSPACE,
    },
  )
}

fn parsed_workspace_name(
  workspace: Option<&serde_json::Value>,
  workspace_id: i64,
) -> Result<String, Never> {
  Ok(
    match workspace
      .and_then(|one| one.get("name"))
      .and_then(serde_json::Value::as_str)
    {
      Some(named) => named.to_string(),
      None => workspace_id.to_string(),
    },
  )
}

fn parsed_floating(window: &serde_json::Value) -> Result<Floating, Never> {
  Ok(
    match window.get("floating").and_then(serde_json::Value::as_bool) {
      Some(true) => Floating::Yes,
      Some(false) | None => Floating::No,
    },
  )
}

fn parsed_pinned(window: &serde_json::Value) -> Result<Pinned, Never> {
  Ok(
    match window.get("pinned").and_then(serde_json::Value::as_bool) {
      Some(true) => Pinned::Yes,
      Some(false) | None => Pinned::No,
    },
  )
}

fn parsed_filling(window: &serde_json::Value) -> Result<Filling, Never> {
  Ok(
    match window.get("fullscreen").and_then(serde_json::Value::as_i64) {
      Some(MAXIMIZED) => Filling::Maximized,
      Some(SCREEN) => Filling::Screen,
      Some(_nothing_hyprland_names_for) => Filling::None,
      None => Filling::None,
    },
  )
}

fn parsed_place(window: &serde_json::Value) -> Result<((i64, i64), (i64, i64)), Never> {
  let Ok(at) = parse_pair(window, "at");
  let Ok(size) = parse_pair(window, "size");
  let Ok(at_3) = origin_or(at);
  let Ok(size_3) = origin_or(size);

  Ok((at_3, size_3))
}

fn origin_or(pair: Option<(i64, i64)>) -> Result<(i64, i64), Never> {
  Ok(match pair {
    Some(pair_2) => pair_2,
    None => ORIGIN,
  })
}

fn parsed_pid(window: &serde_json::Value) -> Result<i64, Never> {
  Ok(
    match window.get("pid").and_then(serde_json::Value::as_i64) {
      Some(pid) => pid,
      None => NO_PROCESS,
    },
  )
}

fn string_or_empty(window: &serde_json::Value, name: &str) -> Result<String, Never> {
  Ok(match window.get(name).and_then(serde_json::Value::as_str) {
    Some(value) => value.to_string(),
    None => String::new(),
  })
}

const NO_WORKSPACE: i64 = 0;

const NO_PROCESS: i64 = 0;

const ORIGIN: (i64, i64) = (0, 0);

const MAXIMIZED: i64 = 1;

const SCREEN: i64 = 2;

fn parse_pair(window: &serde_json::Value, name: &str) -> Result<Option<(i64, i64)>, Never> {
  let pair = match window.get(name).and_then(serde_json::Value::as_array) {
    Some(pair) => pair,
    None => return Ok(None),
  };

  let across = match pair.first().and_then(serde_json::Value::as_i64) {
    Some(across) => across,
    None => return Ok(None),
  };
  let Ok(down) = parsed_down(pair);

  Ok(down.map(|down_2| (across, down_2)))
}

fn parsed_down(pair: &[serde_json::Value]) -> Result<Option<i64>, Never> {
  Ok(pair.get(1).and_then(serde_json::Value::as_i64))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
  pub namespace: String,
  pub address: Option<String>,
  pub x: Option<i64>,
  pub y: Option<i64>,
  pub width: Option<i64>,
  pub height: Option<i64>,
}

fn parse_devices(value: serde_json::Value) -> Result<Vec<Keyboard>, HyprctlError> {
  let listed = match value.get("keyboards").and_then(serde_json::Value::as_array) {
    Some(listed) => listed.clone(),
    None => return Ok(Vec::new()),
  };

  let mut keyboards = Vec::new();

  for one in &listed {
    let keyboard = parsed_keyboard(one)?;
    keyboards.push(keyboard);
  }

  Ok(keyboards)
}

fn parsed_keyboard(one: &serde_json::Value) -> Result<Keyboard, HyprctlError> {
  let name = match one.get("name").and_then(serde_json::Value::as_str) {
    Some(name) => name.to_string(),
    None => return Err(HyprctlError::MissingField(Query::Devices, "name")),
  };
  let Ok(layouts) = parsed_layouts(one);
  let wearing = one
    .get("active_keymap")
    .and_then(serde_json::Value::as_str)
    .map(str::to_string);
  let Ok(leading) = parsed_leading(one);

  Ok(Keyboard {
    name,
    layouts,
    wearing,
    leading,
  })
}

fn parsed_layouts(one: &serde_json::Value) -> Result<Vec<String>, Never> {
  Ok(
    match one.get("layout").and_then(serde_json::Value::as_str) {
      Some(value_2) => value_2
        .split(',')
        .filter_map(|layout| match layout.trim() {
          "" => None,
          name => Some(name.to_string()),
        })
        .collect(),
      None => Vec::new(),
    },
  )
}

fn parsed_leading(one: &serde_json::Value) -> Result<Leading, Never> {
  Ok(match one.get("main").and_then(serde_json::Value::as_bool) {
    Some(true) => Leading::Yes,
    Some(false) | None => Leading::No,
  })
}

fn parse_binds(value: serde_json::Value) -> Result<Vec<BoundKey>, HyprctlError> {
  let listed = match value.as_array() {
    Some(listed) => listed,
    None => return Err(HyprctlError::MissingField(Query::Binds, "a list")),
  };

  let mut binds = Vec::new();

  for one in listed {
    let bind = parsed_bind(one)?;
    binds.push(bind);
  }

  Ok(binds)
}

fn parsed_bind(one: &serde_json::Value) -> Result<BoundKey, HyprctlError> {
  let held = match one.get("modmask").and_then(serde_json::Value::as_u64) {
    Some(held) => held,
    None => return Err(HyprctlError::MissingField(Query::Binds, "modmask")),
  };
  let named = parsed_bind_name(one)?;
  let about = parsed_bind_about(one)?;

  Ok(BoundKey { held, named, about })
}

fn parsed_bind_name(one: &serde_json::Value) -> Result<String, HyprctlError> {
  Ok(match one.get("key").and_then(serde_json::Value::as_str) {
    Some("") => {
      let Ok(named) = coded_bind_name(one);

      named
    }
    Some(named) => named.to_string(),
    None => return Err(HyprctlError::MissingField(Query::Binds, "key")),
  })
}

fn coded_bind_name(one: &serde_json::Value) -> Result<String, Never> {
  Ok(
    match one.get("keycode").and_then(serde_json::Value::as_u64) {
      Some(code) => format!("code:{code}"),
      None => String::new(),
    },
  )
}

fn parsed_bind_about(one: &serde_json::Value) -> Result<String, HyprctlError> {
  Ok(
    match one.get("description").and_then(serde_json::Value::as_str) {
      Some("") => {
        let Ok(about) = dispatcher_about(one);

        about
      }
      Some(about) => about.to_string(),
      None => return Err(HyprctlError::MissingField(Query::Binds, "description")),
    },
  )
}

fn dispatcher_about(one: &serde_json::Value) -> Result<String, Never> {
  Ok(
    match one.get("dispatcher").and_then(serde_json::Value::as_str) {
      Some(dispatcher) => {
        let Ok(about) = dispatcher_argument(one, dispatcher);

        about
      }
      None => String::new(),
    },
  )
}

fn dispatcher_argument(one: &serde_json::Value, dispatcher: &str) -> Result<String, Never> {
  Ok(match one.get("arg").and_then(serde_json::Value::as_str) {
    Some(argument) => format!("{dispatcher} {argument}"),
    None => dispatcher.to_owned(),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Request {
  #[words(word = "dispatch")]
  Dispatch,
  #[words(word = "eval")]
  Script,
}

const SWITCH: &str = "switchxkblayout";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leading {
  Yes,
  No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
  pub name: String,
  pub layouts: Vec<String>,
  pub wearing: Option<String>,
  pub leading: Leading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundKey {
  pub held: u64,
  pub named: String,
  pub about: String,
}

#[must_use = "this effect does nothing until it is run"]
pub fn switch_layout<CompositorConnection: socket::Connection>(
  name: &str,
  which: u32,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Configuration(
            native::ConfigurationStep::SwitchLayout(which),
          )],
        ));
      }
      None => {}
    }

    dispatch(&format!("/{SWITCH} {name} {which}"), connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn switch_layout_with<ProgramService: Programs>(
  mut command: Command,
  name: &str,
  which: u32,
) -> impl Effect<DispatchResult, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    run_control(command.args([SWITCH, name, &which.to_string()]), programs)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchResult {
  Success,
  Failure(String),
}

#[doc = "Clear the login variant when changing layouts because the new layout may reject it."]
fn plain_layouts(layouts: &str) -> Result<String, Never> {
  let Ok(names) = quote(layouts);
  Ok(format!(r#"kb_layout = {names}, kb_variant = """#))
}

const BY_THE_PARSER: &str = "non-legacy parsers";

const COMPLAINED: &str = "error";

fn result_of(output: &std::process::Output) -> Result<DispatchResult, Never> {
  let Ok(printed) = decode(&output.stdout);

  Ok(match output.status.code() {
    Some(0) => {
      let Ok(result) = parse_dispatch_result(&printed.text);

      result
    }
    Some(_) | None => {
      let Ok(complaint) = decode(&output.stderr);

      DispatchResult::Failure(format!("{}{}", printed.text.trim(), complaint.text.trim()))
    }
  })
}

fn parse_dispatch_result(printed: &str) -> Result<DispatchResult, Never> {
  let read = printed.to_lowercase();

  match read.find(COMPLAINED).or_else(|| read.find(BY_THE_PARSER)) {
    Some(_) => Ok(DispatchResult::Failure(printed.trim().to_string())),
    None => Ok(DispatchResult::Success),
  }
}

fn dispatch(
  line: &str,
  connection: &mut impl socket::Connection,
) -> Result<DispatchResult, Never> {
  let at = match socket::socket(socket::Socket::Requests).run(connection) {
    Ok(at) => at,
    Err(why) => return Ok(DispatchResult::Failure(why.to_string())),
  };

  dispatch_at(&at, line).run(connection)
}

#[must_use = "this effect does nothing until it is run"]
pub fn dispatch_at<CompositorConnection: socket::Connection>(
  at: &std::path::Path,
  line: &str,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    Ok(match socket::send_at(at, line).run(connection) {
      Ok(printed) => {
        let Ok(said) = decode(&printed);
        let Ok(result) = parse_dispatch_result(&said.text);

        result
      }
      Err(fault) => DispatchResult::Failure(fault.to_string()),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layouts<'a>(pub &'a str);

#[must_use = "this effect does nothing until it is run"]
pub fn set_default_layout<CompositorConnection: socket::Connection>(
  layout: &str,
  overrides: &[&str],
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Configuration(
            native::ConfigurationStep::Layouts(layout.to_owned()),
          )],
        ));
      }
      None => {}
    }

    let Ok(fields) = plain_layouts(layout);
    let mut script = format!("hl.config({{ input = {{ {fields} }} }})");

    for name in overrides {
      let Ok(device) = quote(name);
      script.push_str(&format!("\nhl.device({{ name = {device}, {fields} }})"));
    }

    request(Request::Script, &script).run(connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_layouts<CompositorConnection: socket::Connection>(
  name: &str,
  layouts: Layouts<'_>,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Configuration(
            native::ConfigurationStep::Layouts(layouts.0.to_owned()),
          )],
        ));
      }
      None => {}
    }

    let Ok(lua) = device_layouts(name, layouts);

    request(Request::Script, &lua).run(connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn set_layouts_with<ProgramService: Programs>(
  command: Command,
  name: &str,
  layouts: Layouts<'_>,
) -> impl Effect<DispatchResult, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    let Ok(lua) = device_layouts(name, layouts);

    request_with(command, Request::Script, &lua).run(programs)
  }
}

fn device_layouts(name: &str, layouts: Layouts<'_>) -> Result<String, Never> {
  let Ok(quoted_name) = quote(name);
  let Ok(fields) = plain_layouts(layouts.0);

  Ok(format!("hl.device({{ name = {quoted_name}, {fields} }})"))
}

const CLOSE_WINDOW: &str = "hl.dsp.window.close()";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayPower {
  On,
  Off,
}

impl DisplayPower {
  #[must_use = "this effect does nothing until it is run"]
  pub fn set<CompositorConnection: socket::Connection>(
    self,
  ) -> impl Effect<DispatchResult, Never, CompositorConnection> {
    move |connection: &mut CompositorConnection| {
      let Ok(endpoint) = connection.native_control();

      match endpoint {
        Some(at) => native_power(self, &at),
        None => lua_power(self, connection),
      }
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn exit<CompositorConnection: socket::Connection>()
-> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(native) = connection.native_control();

    match native {
      Some(at) => match connection.stop_when_unlocked(&at) {
        Ok(native::GuardedStop::Accepted) => Ok(DispatchResult::Success),
        Ok(
          native::GuardedStop::RefusedWhileSecuring | native::GuardedStop::RefusedWhileLocked,
        ) => Ok(DispatchResult::Failure(
          "unlock before logging out".to_owned(),
        )),
        Err(fault) => Ok(DispatchResult::Failure(fault.to_string())),
      },
      None => request(Request::Dispatch, lua::EXIT).run(connection),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
  Focus,
  Close,
  ForceQuit,
}

impl WindowAction {
  #[must_use = "this effect does nothing until it is run"]
  pub fn dispatch<CompositorConnection: socket::Connection>(
    self,
    address: &str,
  ) -> impl Effect<DispatchResult, Never, CompositorConnection> {
    move |connection: &mut CompositorConnection| {
      let Ok(endpoint) = connection.native_control();

      match endpoint {
        Some(at) => {
          return native::result(native::run_steps(
            &at,
            &[native::Step::Window(address.to_owned(), self)],
          ));
        }
        None => {}
      }

      let Ok(dispatcher) = self.dispatcher(address);

      request(Request::Dispatch, &dispatcher).run(connection)
    }
  }

  pub fn dispatcher(self, address: &str) -> Result<String, Never> {
    let Ok(target) = lua::window(address);
    let method = match self {
      Self::Focus => "focus",
      Self::Close => "window.close",
      Self::ForceQuit => "window.kill",
    };

    Ok(format!("hl.dsp.{method}({{ window = {target} }})"))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn reveal_window<CompositorConnection: socket::Connection>(
  address: &str,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Window(
            address.to_owned(),
            WindowAction::Focus,
          )],
        ));
      }
      None => {}
    }

    let Ok(selector) = lua::window(address);
    let script = format!(
      r#"
local window = hl.get_window({selector})
if not window or not window.workspace then return end

local workspace, monitor = window.workspace, window.monitor
if monitor and not window.pinned then
    local visible = monitor.active_special_workspace
    if workspace.special and visible ~= workspace then
        monitor:set_special_workspace({{ workspace = workspace.name }})
    elseif not workspace.special and visible then
        monitor:set_special_workspace({{}})
    end
end
hl.dispatch(hl.dsp.focus({{ window = window }}))
"#
    );

    request(Request::Script, &script).run(connection)
  }
}

fn focus_window(app_id: &str) -> Result<String, Never> {
  let Ok(target) = quote(&format!("class:^({app_id})$"));

  Ok(format!("hl.dsp.focus({{ window = {target} }})"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn focus_application<CompositorConnection: socket::Connection>(
  app_id: &str,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Application(app_id.to_owned())],
        ));
      }
      None => {}
    }

    let Ok(dispatcher) = focus_window(app_id);

    request(Request::Dispatch, &dispatcher).run(connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn paste_into<CompositorConnection: socket::Connection>(
  address: &str,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => {
        return native::result(native::run_steps(
          &at,
          &[native::Step::Paste(address.to_owned())],
        ));
      }
      None => {}
    }

    let Ok(window) = lua::window(address);
    let lua = format!(
      "hl.dispatch(hl.dsp.send_key_state({{ window = {window}, mods = 'CTRL', key = 'v', state = 'down' }}))\n\
     hl.dispatch(hl.dsp.send_key_state({{ window = {window}, mods = 'CTRL', key = 'v', state = 'up' }}))"
    );

    request(Request::Script, &lua).run(connection)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Carrying {
  Window,
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkspaceTarget {
  Relative(i32),
  Number(i64),
}

pub use console_compositor_commands::RequestedDirection;
pub type Direction = RequestedDirection;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileColumn {
  Left,
  Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileEdge {
  Beside,
  Above,
  Below,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeScope {
  Window,
  Aligned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileChange {
  Swap(RequestedDirection),
  Resize(ResizeScope, RequestedDirection),
  Place { column: TileColumn, edge: TileEdge },
  MoveToRoot,
  ToggleSplit,
}

impl TileChange {
  fn dispatcher(self) -> Result<String, Never> {
    Ok(match self {
      Self::Swap(direction) => {
        let Ok(name) = direction.name();
        format!("hl.dsp.window.swap({{ direction = '{name}' }})")
      }
      Self::Resize(scope, direction) => return resize_dispatcher(scope, direction),
      Self::Place { column, edge } => {
        let Ok(dispatcher) = tile_position::dispatcher(column, edge);
        dispatcher
      }
      Self::MoveToRoot => "hl.dsp.layout('movetoroot')".to_owned(),
      Self::ToggleSplit => "hl.dsp.layout('togglesplit')".to_owned(),
    })
  }
}

fn resize_dispatcher(scope: ResizeScope, direction: RequestedDirection) -> Result<String, Never> {
  match scope {
    ResizeScope::Aligned => lua::resize_aligned(direction),
    ResizeScope::Window => {
      let Ok((x, y)) = direction.resize_delta();
      Ok(format!(
        "hl.dsp.window.resize({{ x = {x}, y = {y}, relative = true }})"
      ))
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
  MoveWorkspace {
    target: WorkspaceTarget,
    carrying: Carrying,
  },
  Focus(RequestedDirection),
  Tile(TileChange),
  CloseWindow,
  ToggleFullscreen,
}

impl Action {
  #[must_use = "this effect does nothing until it is run"]
  pub fn dispatch<CompositorConnection: socket::Connection>(
    self,
  ) -> impl Effect<DispatchResult, Never, CompositorConnection> {
    move |connection: &mut CompositorConnection| {
      let Ok(endpoint) = connection.native_control();

      match endpoint {
        Some(at) => native_action(&at, self),
        None => lua_action(self, connection),
      }
    }
  }

  pub fn dispatcher(self) -> Result<String, Never> {
    match self {
      Action::MoveWorkspace { target, carrying } => moved_workspace(target, carrying),
      Action::Focus(direction) => focused_direction(direction),
      Action::Tile(change) => change.dispatcher(),
      Action::CloseWindow => Ok(CLOSE_WINDOW.to_string()),
      Action::ToggleFullscreen => Ok("hl.dsp.window.fullscreen()".to_string()),
    }
  }
}

fn native_power(power: DisplayPower, at: &std::path::Path) -> Result<DispatchResult, Never> {
  use console_compositor_core::output::Power;

  let native = match power {
    DisplayPower::On => Power::On,
    DisplayPower::Off => Power::Off,
  };

  Ok(
    match crate::native::LocalDatagrams::run(native::set_display_power(at, native)) {
      Ok(()) => DispatchResult::Success,
      Err(fault) => DispatchResult::Failure(fault.to_string()),
    },
  )
}

fn lua_power<CompositorConnection: socket::Connection>(
  power: DisplayPower,
  connection: &mut CompositorConnection,
) -> Result<DispatchResult, Never> {
  let dispatcher = match power {
    DisplayPower::On => lua::ENABLE_DISPLAY,
    DisplayPower::Off => lua::DISABLE_DISPLAY,
  };

  request(Request::Dispatch, dispatcher).run(connection)
}

fn native_action(at: &std::path::Path, action: Action) -> Result<DispatchResult, Never> {
  Ok(match native::dispatch(at, action) {
    Ok(()) => DispatchResult::Success,
    Err(fault) => DispatchResult::Failure(fault.to_string()),
  })
}

fn lua_action<CompositorConnection: socket::Connection>(
  action: Action,
  connection: &mut CompositorConnection,
) -> Result<DispatchResult, Never> {
  match action {
    Action::Tile(TileChange::Resize(ResizeScope::Aligned, direction)) => {
      let Ok(callback) = lua::resize_aligned(direction);
      let Ok(script) = lua::dispatch(&callback);
      request(Request::Script, &script).run(connection)
    }
    Action::Tile(TileChange::Place { column, edge }) => {
      tile_position::place(column, edge, connection)
    }
    Action::MoveWorkspace { .. }
    | Action::Focus(_)
    | Action::Tile(
      TileChange::Swap(_)
      | TileChange::Resize(ResizeScope::Window, _)
      | TileChange::MoveToRoot
      | TileChange::ToggleSplit,
    )
    | Action::CloseWindow
    | Action::ToggleFullscreen => {
      let Ok(lua) = action.dispatcher();

      request(Request::Dispatch, &lua).run(connection)
    }
  }
}

fn moved_workspace(target: WorkspaceTarget, carrying: Carrying) -> Result<String, Never> {
  let target_2 = match target {
    WorkspaceTarget::Relative(step) => format!("{step:+}"),
    WorkspaceTarget::Number(number) => number.to_string(),
  };

  onto(&target_2, carrying)
}

fn focused_direction(direction: RequestedDirection) -> Result<String, Never> {
  let Ok(direction_2) = direction.name();

  Ok(format!(
    "hl.dsp.focus({{direction = \"{direction}\"}})",
    direction = direction_2
  ))
}

pub fn onto(where_: &str, carrying: Carrying) -> Result<String, Never> {
  let dispatcher = match carrying {
    Carrying::Window => "hl.dsp.window.move",
    Carrying::None => "hl.dsp.focus",
  };
  let Ok(target) = quote(where_);

  Ok(format!("{dispatcher}({{workspace = {target}}})"))
}

#[must_use = "this effect does nothing until it is run"]
pub fn request<CompositorConnection: socket::Connection>(
  request: Request,
  lua: &str,
) -> impl Effect<DispatchResult, Never, CompositorConnection> {
  move |connection: &mut CompositorConnection| {
    let Ok(line) = request.line(lua);

    dispatch(&line, connection)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn reload_configuration<CompositorConnection: socket::Connection>()
-> impl Effect<DispatchResult, Never, CompositorConnection> {
  |connection: &mut CompositorConnection| {
    let Ok(endpoint) = connection.native_control();

    match endpoint {
      Some(at) => native::result(native::run_steps(
        &at,
        &[native::Step::Configuration(
          native::ConfigurationStep::Reload,
        )],
      )),
      None => dispatch("/reload", connection),
    }
  }
}

impl Request {
  pub fn line(self, lua: &str) -> Result<String, Never> {
    let Ok(word) = self.word();

    Ok(format!("/{word} {lua}"))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn request_with<ProgramService: Programs>(
  mut command: Command,
  request: Request,
  lua: &str,
) -> impl Effect<DispatchResult, Never, ProgramService> {
  move |programs: &mut ProgramService| {
    let Ok(word) = request.word();

    run_control(command.args([word, lua]), programs)
  }
}

fn run_control(
  command: &mut Command,
  programs: &mut impl Programs,
) -> Result<DispatchResult, Never> {
  Ok(match programs.capture(command) {
    Ok(output) => {
      let Ok(result) = result_of(&output);

      result
    }
    Err(fault) => DispatchResult::Failure(format!("no hyprctl to run: {fault}")),
  })
}

pub fn clients(
  clients: &serde_json::Value,
) -> Result<impl Iterator<Item = &serde_json::Value>, Never> {
  Ok(clients.as_array().into_iter().flatten())
}

pub fn windows(workspace: &serde_json::Value) -> Result<Option<i64>, Never> {
  Ok(workspace.get("windows").and_then(serde_json::Value::as_i64))
}

pub fn workspace(workspace: &serde_json::Value) -> Result<Option<&str>, Never> {
  Ok(workspace.get("name").and_then(serde_json::Value::as_str))
}

pub fn front_of(monitor: &serde_json::Value) -> Result<Option<Workspace>, Never> {
  match monitor.get("activeWorkspace") {
    Some(value) => {
      let Ok(workspace) = parse_workspace(value);

      Ok(workspace)
    }
    None => Ok(None),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
  pub x: i64,
  pub y: i64,
  pub width: i64,
  pub height: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visible {
  Yes,
  No,
}

impl Layer {
  pub fn visibility(&self) -> Result<Visible, Never> {
    Ok(match self.height {
      Some(..=0) => Visible::No,
      Some(1..) | None => Visible::Yes,
    })
  }

  pub fn corner(&self) -> Result<Option<Frame>, Never> {
    let Ok(placed) = both_numbers(self.x, self.y);
    let Ok(sized) = both_numbers(self.width, self.height);

    Ok(match (placed, sized) {
      (Some((across, down)), Some((wide, tall))) => Some(Frame {
        x: across,
        y: down,
        width: wide,
        height: tall,
      }),
      (None, _) | (_, None) => None,
    })
  }
}

fn both_numbers(across: Option<i64>, down: Option<i64>) -> Result<Option<(i64, i64)>, Never> {
  Ok(match (across, down) {
    (Some(across_2), Some(down_2)) => Some((across_2, down_2)),
    (Some(_), None) | (None, Some(_)) | (None, None) => None,
  })
}

pub use console_monitor::Monitor;

pub fn monitors(monitors: &serde_json::Value) -> Result<Vec<Monitor>, Never> {
  Ok(
    monitors
      .as_array()
      .into_iter()
      .flatten()
      .flat_map(|monitor| {
        let named = monitor.get("name").and_then(serde_json::Value::as_str)?;
        let wide = monitor.get("width").and_then(serde_json::Value::as_i64);
        let tall = monitor.get("height").and_then(serde_json::Value::as_i64);

        Some(Monitor {
          named: named.to_string(),
          size: wide.zip(tall),
          scale: monitor.get("scale").and_then(serde_json::Value::as_f64),
          refresh: monitor
            .get("refreshRate")
            .and_then(serde_json::Value::as_f64),
          transform: monitor.get("transform").and_then(serde_json::Value::as_i64),
        })
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Floating {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pinned {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filling {
  None,
  Maximized,
  Screen,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  reason = "the input rule checks serde before cfg_attr expands"
)]
#[expect(
  explicit064_no_unvalidated_input,
  reason = "the versioned event client limits the complete snapshot frame before deserializing this record"
)]
pub struct Window {
  pub address: String,
  pub title: String,
  pub first_class: String,
  pub first_title: String,
  pub workspace: i64,
  pub workspace_named: String,
  pub monitor: Option<i64>,
  pub floating: Floating,
  pub pinned: Pinned,
  pub filling: Filling,
  pub at: (i64, i64),
  pub size: (i64, i64),
  pub pid: i64,
}

const SAID_NOTHING: &str = "";

const SAID_NO_NUMBER: i64 = 0;

fn word_in(of: &serde_json::Value, name: &str) -> Result<String, Never> {
  Ok(match of.get(name).and_then(serde_json::Value::as_str) {
    Some(value) => value.to_string(),
    None => SAID_NOTHING.to_string(),
  })
}

fn number_field(of: &serde_json::Value, name: &str) -> Result<i64, Never> {
  Ok(match of.get(name).and_then(serde_json::Value::as_i64) {
    Some(number) => number,
    None => SAID_NO_NUMBER,
  })
}

fn pair(window: &serde_json::Value, name: &str) -> Result<(i64, i64), Never> {
  let value = window.get(name);

  let across = value
    .and_then(|both| both.get(0))
    .and_then(serde_json::Value::as_i64);
  let down = value
    .and_then(|both| both.get(1))
    .and_then(serde_json::Value::as_i64);

  Ok(match (across, down) {
    (Some(across_2), Some(down_2)) => (across_2, down_2),
    (None, _) | (_, None) => (0, 0),
  })
}

pub fn windows_open(clients: &serde_json::Value) -> Result<Vec<Window>, Never> {
  let mut open = Vec::new();

  for window in clients.as_array().into_iter().flatten() {
    let Ok(opened) = opened_window(window);

    match opened {
      Some(opened_2) => open.push(opened_2),
      None => {}
    }
  }

  Ok(open)
}

fn opened_window(window: &serde_json::Value) -> Result<Option<Window>, Never> {
  let address = match window.get("address").and_then(serde_json::Value::as_str) {
    Some(address) => address,
    None => return Ok(None),
  };
  let Ok(opened) = said_window(window, address);

  Ok(Some(opened))
}

fn said_window(window: &serde_json::Value, address: &str) -> Result<Window, Never> {
  let Ok(title) = word_in(window, "title");
  let Ok(first_class) = word_in(window, "initialClass");
  let Ok(first_title) = word_in(window, "initialTitle");
  let workspace = window.get("workspace");
  let Ok(at) = pair(window, "at");
  let Ok(size) = pair(window, "size");
  let Ok(workspace_id) = said_workspace_id(workspace);
  let Ok(workspace_named) = said_workspace_name(workspace);
  let Ok(pid) = number_field(window, "pid");
  let Ok(filling) = said_filling(window);
  let Ok(floating) = said_floating(window);
  let Ok(pinned) = said_pinned(window);

  Ok(Window {
    address: address.to_string(),
    title,
    first_class,
    first_title,
    workspace: workspace_id,
    workspace_named,
    monitor: window.get("monitor").and_then(serde_json::Value::as_i64),
    floating,
    pinned,
    filling,
    at,
    size,
    pid,
  })
}

fn said_workspace_id(workspace: Option<&serde_json::Value>) -> Result<i64, Never> {
  Ok(match workspace {
    Some(workspace_2) => {
      let Ok(id) = number_field(workspace_2, "id");

      id
    }
    None => SAID_NO_NUMBER,
  })
}

fn said_workspace_name(workspace: Option<&serde_json::Value>) -> Result<String, Never> {
  Ok(match workspace {
    Some(workspace_3) => {
      let Ok(named) = word_in(workspace_3, "name");

      named
    }
    None => SAID_NOTHING.to_string(),
  })
}

fn said_floating(window: &serde_json::Value) -> Result<Floating, Never> {
  Ok(
    match window.get("floating").and_then(serde_json::Value::as_bool) {
      Some(true) => Floating::Yes,
      Some(false) | None => Floating::No,
    },
  )
}

fn said_pinned(window: &serde_json::Value) -> Result<Pinned, Never> {
  Ok(
    match window.get("pinned").and_then(serde_json::Value::as_bool) {
      Some(true) => Pinned::Yes,
      Some(false) | None => Pinned::No,
    },
  )
}

fn said_filling(window: &serde_json::Value) -> Result<Filling, Never> {
  Ok(
    match window.get("fullscreen").and_then(serde_json::Value::as_i64) {
      Some(value) => {
        let Ok(filling) = filling_of(value);

        filling
      }
      None => Filling::None,
    },
  )
}

fn filling_of(value: i64) -> Result<Filling, Never> {
  Ok(match value {
    1 => Filling::Maximized,
    2 => Filling::Screen,
    _filling_nothing => Filling::None,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn instance<LocationService: Locations>()
-> impl Effect<Option<String>, Never, LocationService> {
  |locations: &mut LocationService| {
    let Ok(control) = locations.variable(native::CONTROL_ENV);

    match control {
      Some(endpoint) => {
        let Ok(identity) = control_identity(&endpoint);

        Ok(Some(identity))
      }
      None => {
        let Ok(signature) = hyprland_signature(locations);

        Ok(signature)
      }
    }
  }
}

fn control_identity(endpoint: &std::ffi::OsStr) -> Result<String, Never> {
  use std::hash::{Hash, Hasher};
  let mut identity = std::collections::hash_map::DefaultHasher::new();
  endpoint.hash(&mut identity);

  Ok(format!("console-{:016x}", identity.finish()))
}

fn hyprland_signature<LocationService: Locations>(
  locations: &mut LocationService,
) -> Result<Option<String>, Never> {
  let Ok(value) = locations.variable(session::SIGNATURE);

  Ok(match value {
    Some(signature) => {
      let Ok(named) = unicode_signature(signature);

      named
    }
    None => None,
  })
}

fn unicode_signature(signature: std::ffi::OsString) -> Result<Option<String>, Never> {
  Ok(match signature.into_string() {
    Ok(text) => match text.len() {
      0 => None,
      1.. => Some(text),
    },
    Err(_non_unicode_signature) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  const TWO_SCREENS: &str = r#"[
        {"name":"eDP-1","width":2560,"height":1600,"scale":2.50,
         "refreshRate":143.97,"transform":1},
        {"name":"HEADLESS-2","width":1600,"height":2560,"scale":1.00}]"#;

  const TWO_BOARDS: &str = r#"{"keyboards":[
        {"name":"hl-virtual-keyboard-console-keyboard","layout":"us",
         "active_keymap":"English (US)","main":false},
        {"name":"lab31---keyboard","layout":"us,th",
         "active_keymap":"Thai","main":true}]}"#;

  #[test]
  fn changing_alphabets_replaces_the_login_variant() {
    let Ok(script) = device_layouts("keyboard", Layouts("us,th"));
    assert_eq!(
      script,
      r#"hl.device({ name = "keyboard", kb_layout = "us,th", kb_variant = "" })"#
    );
  }

  #[test]
  fn an_app_asked_for_again_is_its_window_brought_forward_and_nothing_else() {
    assert_eq!(
      focus_window("books"),
      Ok(r#"hl.dsp.focus({ window = "class:^(books)$" })"#.to_string())
    );
  }

  #[test]
  fn the_board_someone_is_typing_on_is_the_one_the_compositor_leads_with()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_BOARDS)?;
    let keyboards = parse_devices(value)?;

    let leading: Vec<&str> = keyboards
      .iter()
      .filter_map(|keyboard| match keyboard.leading {
        Leading::Yes => Some(keyboard.name.as_str()),
        Leading::No => None,
      })
      .collect();

    assert_eq!(leading, ["lab31---keyboard"], "{keyboards:?}");
    assert_eq!(
      keyboards.first().map(|keyboard| keyboard.leading),
      Some(Leading::No)
    );

    Ok(())
  }

  #[test]
  fn a_screen_is_named_measured_and_scaled() -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_SCREENS)?;
    let Ok(monitors) = monitors(&value);

    assert_eq!(
      monitors.first(),
      Some(&Monitor {
        named: "eDP-1".to_string(),
        size: Some((2560, 1600)),
        scale: Some(2.5),
        refresh: Some(143.97),
        transform: Some(1),
      })
    );

    Ok(())
  }

  #[test]
  fn every_screen_is_answered_in_the_order_the_compositor_gave_them() -> Result<(), Box<dyn Error>>
  {
    let value = read_value(TWO_SCREENS)?;
    let Ok(monitors) = monitors(&value);
    let named: Vec<&str> = monitors
      .iter()
      .map(|monitor| monitor.named.as_str())
      .collect();

    assert_eq!(named, ["eDP-1", "HEADLESS-2"]);

    Ok(())
  }

  #[test]
  fn a_screen_that_says_nothing_about_a_turn_is_not_a_screen_standing_upright()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_SCREENS)?;
    let Ok(monitors) = monitors(&value);

    assert_eq!(monitors.get(1).and_then(|monitor| monitor.transform), None);

    Ok(())
  }

  #[test]
  fn a_screen_that_says_no_size_is_a_screen_without_one_rather_than_one_of_zero()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"[{"name":"HEADLESS-2"}]"#)?;
    let Ok(monitors) = monitors(&value);

    assert_eq!(
      monitors.first(),
      Some(&Monitor {
        named: "HEADLESS-2".to_string(),
        size: None,
        scale: None,
        refresh: None,
        transform: None,
      })
    );

    Ok(())
  }

  #[test]
  fn a_turned_screen_is_as_wide_as_it_looks_rather_than_as_wide_as_its_mode()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(
      r#"[{"name":"HEADLESS-1","width":1600,"height":2560,"scale":2.5,"transform":1}]"#,
    )?;

    let Ok(monitors) = monitors(&value);
    let turned = monitors.first().ok_or("expected a screen")?;
    let Ok(logical) = turned.logical();

    assert_eq!(
      logical,
      Some(Size {
        width: 1024,
        height: 640
      })
    );

    Ok(())
  }

  #[test]
  fn a_screen_standing_upright_is_its_mode_over_its_scale() -> Result<(), Box<dyn Error>> {
    let value = read_value(
      r#"[{"name":"HEADLESS-2","width":2560,"height":1600,"scale":2.0,"transform":0}]"#,
    )?;

    let Ok(monitors) = monitors(&value);
    let upright = monitors.first().ok_or("expected a screen")?;
    let Ok(logical) = upright.logical();

    assert_eq!(
      logical,
      Some(Size {
        width: 1280,
        height: 800
      })
    );

    Ok(())
  }

  #[test]
  fn every_quarter_a_screen_can_stand_at_is_as_wide_as_it_looks() -> Result<(), Box<dyn Error>> {
    let value = read_value(
      r#"[{"name":"A","width":1600,"height":2560,"scale":2.5,"transform":2},
                {"name":"B","width":1600,"height":2560,"scale":2.5,"transform":3},
                {"name":"C","width":1600,"height":2560,"scale":2.5,"transform":5}]"#,
    )?;

    let Ok(monitors) = monitors(&value);
    let logical: Vec<Option<Size<u32>>> = monitors
      .iter()
      .map(|monitor| {
        let Ok(logical) = monitor.logical();

        logical
      })
      .collect();

    assert_eq!(
      logical,
      vec![
        Some(Size {
          width: 640,
          height: 1024
        }),
        Some(Size {
          width: 1024,
          height: 640
        }),
        None
      ],
      "upside down keeps its sides, the other quarter swaps them, and a flipped screen is not guessed at"
    );

    Ok(())
  }

  #[test]
  fn a_screen_that_will_not_say_how_big_it_is_says_nothing_rather_than_zero_by_zero()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"[{"name":"HEADLESS-2"}]"#)?;
    let Ok(monitors) = monitors(&value);
    let unmeasured = monitors.first().ok_or("expected a screen")?;

    assert_eq!(unmeasured.logical(), Ok(None));

    Ok(())
  }

  #[test]
  fn a_screen_with_no_name_is_no_screen_anyone_could_ask_after() -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"[{"width":2560,"height":1600}]"#)?;
    let Ok(monitors) = monitors(&value);

    assert_eq!(monitors, []);

    Ok(())
  }

  #[test]
  fn nothing_at_all_is_no_screens_rather_than_a_reading_of_the_wrong_thing()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"{"eDP-1":{"levels":{}}}"#)?;
    let Ok(monitors) = monitors(&value);

    assert_eq!(monitors, []);

    Ok(())
  }

  const IN_FRONT: &str = r#"{"id":3,"name":"3","windows":2,"lastwindowtitle":"a folder"}"#;

  #[test]
  fn the_workspace_in_front_says_its_name_and_what_it_holds() -> Result<(), Box<dyn Error>> {
    let value = read_value(IN_FRONT)?;

    assert_eq!(windows(&value), Ok(Some(2)));
    assert_eq!(workspace(&value), Ok(Some("3")));

    Ok(())
  }

  #[test]
  fn a_workspace_that_counts_nothing_is_not_a_workspace_holding_nothing()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"{"id":3,"name":"3"}"#)?;

    assert_eq!(windows(&value), Ok(None));

    let value_2 = read_value(r#"{"id":3,"name":"3","windows":0}"#)?;

    assert_eq!(windows(&value_2), Ok(Some(0)));

    Ok(())
  }

  fn one_layer(text: &str) -> Result<Layer, Box<dyn Error>> {
    let value = read_value(text)?;
    let Ok(layer) = parse_layer(&value);

    Ok(match layer {
      Some(layer_2) => layer_2,
      None => Layer {
        namespace: String::new(),
        address: None,
        x: None,
        y: None,
        width: None,
        height: None,
      },
    })
  }

  #[test]
  fn a_surface_stands_where_the_compositor_says_it_does() -> Result<(), Box<dyn Error>> {
    let layer = one_layer(r#"{"namespace":"launcher","x":260,"y":140,"w":1400,"h":900}"#)?;

    assert_eq!(
      layer.corner(),
      Ok(Some(Frame {
        x: 260,
        y: 140,
        width: 1400,
        height: 900
      }))
    );

    Ok(())
  }

  #[test]
  fn a_corner_half_said_is_no_corner_rather_than_a_corner_with_zero_in_it()
  -> Result<(), Box<dyn Error>> {
    let layer = one_layer(r#"{"namespace":"launcher","y":140,"w":1400,"h":900}"#)?;

    assert_eq!(layer.corner(), Ok(None));

    Ok(())
  }

  #[test]
  fn a_surface_the_compositor_gave_no_height_for_is_drawn_rather_than_gone()
  -> Result<(), Box<dyn Error>> {
    let unsaid = one_layer(r#"{"namespace":"launcher"}"#)?;
    let flat = one_layer(r#"{"namespace":"launcher","h":0}"#)?;
    let tall = one_layer(r#"{"namespace":"launcher","h":900}"#)?;

    assert_eq!(unsaid.visibility(), Ok(Visible::Yes));
    assert_eq!(flat.visibility(), Ok(Visible::No));
    assert_eq!(tall.visibility(), Ok(Visible::Yes));

    Ok(())
  }

  const ON_THE_SCREEN: &str = r#"{"eDP-1":{"levels":{
        "0":[{"namespace":"awww-daemon","address":"0x1","h":1600}],
        "2":[{"namespace":"console-bar","address":"0x2","h":40}],
        "3":[{"namespace":"launcher","address":"0x3","h":0}]}}}"#;

  fn layers_of(text: &str) -> Result<Vec<Layer>, Box<dyn Error>> {
    let value = read_value(text)?;
    let layers = said_of(Layers, value)?;

    Ok(layers)
  }

  #[test]
  fn every_surface_is_walked_whichever_level_it_is_drawn_on() -> Result<(), Box<dyn Error>> {
    let up = layers_of(ON_THE_SCREEN)?;
    let named: Vec<&str> = up.iter().map(|layer| layer.namespace.as_str()).collect();

    assert_eq!(named, ["awww-daemon", "console-bar", "launcher"]);

    Ok(())
  }

  #[test]
  fn a_surface_no_one_can_see_is_still_a_surface_the_walk_hands_over()
  -> Result<(), Box<dyn Error>> {
    let layers = layers_of(ON_THE_SCREEN)?;

    let hidden: Vec<String> = layers.into_iter().flat_map(|layer| layer.address).collect();

    assert_eq!(hidden, ["0x1", "0x2", "0x3"]);

    Ok(())
  }

  #[test]
  fn the_monitors_answer_walked_as_layers_is_nothing_rather_than_a_guess()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_SCREENS)?;
    let walked = match said_of(Layers, value) {
      Ok(_answer) => "an answer",
      Err(HyprctlError::MissingField(_, _)) => "a field it did not have",
      Err(
        HyprctlError::Spawn(_, _)
        | HyprctlError::Socket(_, _)
        | HyprctlError::Failed(_, _)
        | HyprctlError::Parse(_, _)
        | HyprctlError::Console(_, _)
        | HyprctlError::Json(_),
      ) => "some other fault",
    };

    assert_eq!(walked, "a field it did not have");

    Ok(())
  }

  const OPEN: &str = r#"[
        {"address":"0xa","workspace":{"id":3,"name":"3"}},
        {"address":"0xb","workspace":{"id":4,"name":"4"}}]"#;

  #[test]
  fn a_window_says_where_it_is_and_what_it_is_called() -> Result<(), Box<dyn Error>> {
    let value = read_value(OPEN)?;
    let open = said_of(Clients, value)?;
    let first = open.first();

    assert_eq!(first.map(|window| window.address.as_str()), Some("0xa"));
    assert_eq!(
      first.map(|window| window.workspace_named.as_str()),
      Some("3")
    );

    Ok(())
  }

  #[test]
  fn no_windows_open_is_an_answer_and_not_a_failure() -> Result<(), Box<dyn Error>> {
    let value = read_value("[]")?;
    let Ok(clients) = clients(&value);

    assert_eq!(clients.count(), 0);

    Ok(())
  }

  #[test]
  fn a_question_is_spelled_the_way_hyprctl_spells_it() {
    assert_eq!(Query::Layers.words(), Ok(["layers", "-j"].as_slice()));
    assert_eq!(
      Query::EveryMonitor.words(),
      Ok(["monitors", "all", "-j"].as_slice())
    );
  }

  #[test]
  fn what_would_not_be_read_says_so_rather_than_answering() {
    let value = match read_value("hyprland is not running") {
      Ok(_answered) => "it was read as an answer",
      Err(_not_an_answer) => "it was not read",
    };

    assert_eq!(
      value, "it was not read",
      "an answer no one can read is not an empty desktop"
    );
  }

  const TWO_WINDOWS: &str = r#"[
        {"address":"0x1","title":"a shell","initialClass":"foot",
         "initialTitle":"foot","workspace":{"id":2,"name":"2"},"monitor":0,
         "floating":false,"pinned":false,"fullscreen":0,
         "at":[10,20],"size":[800,600],"pid":4242},
        {"address":"0x2","title":"pictures","initialClass":"imv",
         "initialTitle":"imv","workspace":{"id":-99,"name":"special:sky"},
         "floating":true,"pinned":true,"fullscreen":2,
         "at":[0,0],"size":[1024,640],"pid":4243}]"#;

  #[test]
  fn a_window_is_read_by_what_it_was_called_when_it_opened() -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_WINDOWS)?;
    let Ok(open) = windows_open(&value);
    let first = open.first().map(|window| window.first_class.as_str());

    assert_eq!(first, Some("foot"));

    Ok(())
  }

  #[test]
  fn what_a_window_is_doing_is_a_name_rather_than_a_flag() -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_WINDOWS)?;
    let Ok(open) = windows_open(&value);
    let doing = open
      .iter()
      .map(|window| (window.floating, window.pinned, window.filling))
      .collect::<Vec<_>>();

    assert_eq!(
      doing,
      [
        (Floating::No, Pinned::No, Filling::None),
        (Floating::Yes, Pinned::Yes, Filling::Screen),
      ]
    );

    Ok(())
  }

  #[test]
  fn a_workspace_is_kept_by_its_number_and_by_its_name() -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_WINDOWS)?;
    let Ok(open) = windows_open(&value);
    let sky = open
      .get(1)
      .map(|window| (window.workspace, window.workspace_named.as_str()));

    assert_eq!(sky, Some((-99, "special:sky")));

    Ok(())
  }

  #[test]
  fn a_window_on_no_screen_says_so_rather_than_answering_the_first_one()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_WINDOWS)?;
    let Ok(open) = windows_open(&value);
    let screens = open.iter().map(|window| window.monitor).collect::<Vec<_>>();

    assert_eq!(screens, [Some(0), None]);

    Ok(())
  }

  #[test]
  fn a_window_with_no_address_is_not_a_window_this_can_be_told_about()
  -> Result<(), Box<dyn Error>> {
    let value = read_value(r#"[{"title":"untitled"},{"address":"0x3"}]"#)?;
    let Ok(open) = windows_open(&value);
    let addresses = open
      .iter()
      .map(|window| window.address.as_str())
      .collect::<Vec<_>>();

    assert_eq!(addresses, ["0x3"]);

    Ok(())
  }

  #[test]
  fn where_a_window_is_and_how_big_it_is_come_back_as_pairs() -> Result<(), Box<dyn Error>> {
    let value = read_value(TWO_WINDOWS)?;
    let Ok(open) = windows_open(&value);
    let first = open.first().map(|window| (window.at, window.size));

    assert_eq!(first, Some(((10, 20), (800, 600))));

    Ok(())
  }

  fn workspaces_of(value: serde_json::Value) -> Result<Vec<Workspace>, Box<dyn Error>> {
    let found = said_of(Workspaces, value)?;

    Ok(found)
  }

  #[test]
  fn the_workspaces_come_back_in_the_order_a_bar_draws_them() -> Result<(), Box<dyn Error>> {
    let value = serde_json::json!([
        {"id": 3, "name": "3", "windows": 1},
        {"id": 1, "name": "1", "windows": 2},
        {"id": 2, "name": "2", "windows": 0}
    ]);
    let found = workspaces_of(value)?;
    let numbered: Vec<i64> = found.iter().map(|one| one.id).collect();

    assert_eq!(numbered, [1, 2, 3]);

    Ok(())
  }

  #[test]
  fn a_workspace_with_a_name_of_its_own_keeps_it() -> Result<(), Box<dyn Error>> {
    let found = workspaces_of(serde_json::json!([{"id": -98, "name": "special:magic"}]))?;

    assert_eq!(
      found.first().map(|one| one.named.as_str()),
      Some("special:magic"),
      "{found:?}"
    );

    Ok(())
  }

  #[test]
  fn a_workspace_nothing_numbered_is_not_a_workspace() -> Result<(), Box<dyn Error>> {
    let found = workspaces_of(serde_json::json!([{"name": "3"}, {"id": 4, "name": "4"}]))?;

    assert_eq!(found.len(), 1, "{found:?}");

    Ok(())
  }

  #[test]
  fn the_workspace_in_front_is_read_the_same_way_one_in_the_list_is() {
    let value = serde_json::json!({"id": 2, "name": "2", "windows": 1});
    let front = parse_workspace(&value);

    assert_eq!(
      front,
      Ok(Some(Workspace {
        id: 2,
        named: "2".to_string(),
        windows: Some(1)
      }))
    );
  }

  #[test]
  fn a_compositor_that_answered_nothing_says_so_rather_than_naming_a_workspace() {
    let none = said_of(Workspaces, serde_json::json!({}));
    let no_one = parse_workspace(&serde_json::json!({}));

    assert!(matches!(
      none,
      Err(HyprctlError::MissingField(Query::Workspaces, "a list"))
    ));
    assert_eq!(no_one, Ok(None));
  }

  type Failure = Box<dyn std::error::Error>;

  fn exchange(
    listener: &std::os::unix::net::UnixListener,
    answer: &[u8],
  ) -> std::io::Result<String> {
    use console_operating_system_descriptors::{Conditions, WatchSource};
    use std::io::Write;

    let mut sockets = [WatchSource::from((listener, Conditions::READABLE))];
    let patience = console_core_time::Duration::new(2, 0);

    waited_for_listener(&mut sockets, &patience)?;

    let mut asking = accepted_request(listener)?;
    let asked = asked_request(&asking)?;
    asking.write_all(answer)?;

    Ok(asked)
  }

  fn accepted_request(
    listener: &std::os::unix::net::UnixListener,
  ) -> std::io::Result<std::os::unix::net::UnixStream> {
    let (asking, _) = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::accept(listener),
    )?;
    asking.set_nonblocking(false)?;
    asking.set_read_timeout(Some(socket::PATIENCE))?;
    asking.set_write_timeout(Some(socket::PATIENCE))?;

    Ok(asking)
  }

  fn waited_for_listener(
    sockets: &mut [console_operating_system_descriptors::WatchSource<'_>],
    patience: &console_core_time::Duration,
  ) -> std::io::Result<()> {
    match console_operating_system_descriptors::wait_sources(sockets, Some(patience)) {
      Ok(0) => Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
      Ok(_ready) => Ok(()),
      Err(fault) => Err(std::io::Error::from(fault)),
    }
  }

  fn asked_request(asking: &std::os::unix::net::UnixStream) -> std::io::Result<String> {
    use std::io::BufRead;

    let mut reading = std::io::BufReader::new(asking);
    let waiting = reading.fill_buf()?;
    let request = std::str::from_utf8(waiting)
      .map_err(|fault| std::io::Error::new(std::io::ErrorKind::InvalidData, fault))?;

    Ok(request.to_owned())
  }

  fn fake_socket<T>(
    answer: &[u8],
    ask: impl FnOnce(&std::path::Path) -> T,
  ) -> Result<(T, String), Failure> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::private("compositor"),
    )?;
    let at = folder.join("compositor.sock");
    let listener = bound_listener(&at)?;
    let response = asked_on_socket(&listener, answer, &at, ask);
    removed_socket(&at, &folder)?;
    let (reply, exchanged) = response?;
    let request = exchanged?;

    Ok((reply, request))
  }

  fn bound_listener(at: &std::path::Path) -> Result<std::os::unix::net::UnixListener, Failure> {
    let listener = console_operating_system::unix_stream::LocalSocket::run(
      console_operating_system::unix_stream::bind(at),
    )?;
    listener.set_nonblocking(true)?;

    Ok(listener)
  }

  fn asked_on_socket<T>(
    listener: &std::os::unix::net::UnixListener,
    answer: &[u8],
    at: &std::path::Path,
    ask: impl FnOnce(&std::path::Path) -> T,
  ) -> Result<(T, std::io::Result<String>), Failure> {
    std::thread::scope(|scope| {
      let server = scope.spawn(move || exchange(listener, answer));
      let reply = ask(at);
      let heard = console_program_lifetime::threads::join_scoped(server)
        .map_err(|_panic| "the listener stopped before reporting a request")?;

      Ok((reply, heard))
    })
  }

  fn removed_socket(at: &std::path::Path, folder: &std::path::Path) -> Result<(), Failure> {
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_file(at),
    )?;
    console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::remove_directory(folder),
    )?;

    Ok(())
  }

  #[test]
  fn binds_requests_json_over_both_transports() {
    let Ok(words) = Query::Binds.words();
    let Ok(line) = Query::Binds.line();

    assert_eq!(words, &["binds", "-j"]);
    assert_eq!(line, "j/binds");
  }

  #[test]
  fn a_question_is_asked_on_the_socket_the_way_hyprctl_writes_it() -> Result<(), Failure> {
    let (answer, asked) = fake_socket(br#"{"id": 2, "name": "2", "windows": 1}"#, |at| {
      LocalCompositor::run(ask_at(at, ActiveWorkspace))
    })?;

    assert_eq!(asked, "j/activeworkspace");
    assert!(
      matches!(answer, Ok(Some(Workspace { id: 2, .. }))),
      "{answer:?}"
    );

    Ok(())
  }

  #[test]
  fn a_recorded_monitor_read_can_be_replayed_from_the_cache() -> Result<(), Failure> {
    let kept = std::cell::Cell::new(String::new());
    let (answer, asked) =
      fake_socket(br#"[{"name":"eDP-1","width":1920,"height":1200}]"#, |at| {
        ask_recorded_at(
          at,
          Monitors,
          |said| kept.set(said.to_owned()),
          &mut LocalCompositor::default(),
        )
      })?;
    let monitors = answer?;
    let replayed = read(Monitors, &kept.into_inner())?;

    assert_eq!(asked, "j/monitors");
    assert_eq!(replayed, monitors);

    Ok(())
  }

  #[test]
  fn a_refused_monitor_read_leaves_the_cache_alone() -> Result<(), Failure> {
    let kept = std::cell::Cell::new(String::from(r#"[{"name":"eDP-1"}]"#));
    let (answer, _asked) = fake_socket(br#"{"error":"unavailable"}"#, |at| {
      ask_recorded_at(
        at,
        Monitors,
        |said| kept.set(said.to_owned()),
        &mut LocalCompositor::default(),
      )
    })?;

    assert!(matches!(
      answer,
      Err(HyprctlError::MissingField(Query::Monitors, "a list"))
    ));
    assert_eq!(kept.into_inner(), r#"[{"name":"eDP-1"}]"#);

    Ok(())
  }

  #[test]
  fn a_window_titled_in_latin_1_is_read_beside_the_others_rather_than_losing_them_all()
  -> Result<(), Failure> {
    let (answer, _asked) = fake_socket(
      b"[{\"address\":\"0x1\",\"title\":\"Inbox \xe2\x80\x94 Mail\"},\
              {\"address\":\"0x2\",\"title\":\"tradu\xe7\xe3ocoletiva.docx\"}]",
      |at| LocalCompositor::run(ask_at(at, Clients)),
    )?;
    let windows = answer?;
    let titles: Vec<String> = windows.into_iter().map(|window| window.title).collect();

    assert_eq!(titles, ["Inbox — Mail", "traduçãocoletiva.docx"]);

    Ok(())
  }

  #[test]
  fn each_title_is_read_the_way_its_own_window_wrote_it() -> Result<(), Failure> {
    let (answer, _asked) = fake_socket(
            b"[\n\t{\n\t\t\"address\": \"0x1\",\n\t\t\"title\": \"Inbox \xe2\x80\x94 Mail\"\n\t},\
              \n\t{\n\t\t\"address\": \"0x2\",\n\t\t\"title\": \"\x84Fu\xdf\x93\"\n\t},\
              \n\t{\n\t\t\"address\": \"0x3\",\n\t\t\"title\": \"Caf\xe9 \\\"Le Bon\\\"\"\n\t}\n]",
          |at| LocalCompositor::run(ask_at(at, Clients)),
        )?;
    let windows = answer?;
    let titles: Vec<String> = windows.into_iter().map(|window| window.title).collect();

    assert_eq!(titles, ["Inbox — Mail", "„Fuß“", "Café \"Le Bon\""]);

    Ok(())
  }

  #[test]
  fn every_question_has_the_line_hyprctl_would_have_sent() {
    assert_eq!(Query::Layers.line(), Ok("j/layers".to_string()));
    assert_eq!(Query::EveryMonitor.line(), Ok("j/monitors all".to_string()));
  }

  #[test]
  fn typed_workspace_and_window_actions_spell_the_native_dispatchers() {
    for (action, expected) in [
      (
        Action::MoveWorkspace {
          target: WorkspaceTarget::Relative(1),
          carrying: Carrying::None,
        },
        r#"hl.dsp.focus({workspace = "+1"})"#,
      ),
      (
        Action::MoveWorkspace {
          target: WorkspaceTarget::Number(10),
          carrying: Carrying::Window,
        },
        r#"hl.dsp.window.move({workspace = "10"})"#,
      ),
      (
        Action::Focus(RequestedDirection::Down),
        r#"hl.dsp.focus({direction = "down"})"#,
      ),
      (Action::CloseWindow, "hl.dsp.window.close()"),
      (Action::ToggleFullscreen, "hl.dsp.window.fullscreen()"),
    ] {
      let Ok(lua) = action.dispatcher();
      let Ok(line) = Request::Dispatch.line(&lua);

      assert_eq!(line, format!("/dispatch {expected}"));
    }
  }

  #[test]
  fn a_dispatch_is_told_on_the_socket_and_a_refusal_is_a_failure() -> Result<(), Failure> {
    let Ok(line) = Request::Dispatch.line(CLOSE_WINDOW);
    let (Ok(taken), asked) =
      fake_socket(b"ok", |at| LocalCompositor::run(dispatch_at(at, &line)))?;

    assert_eq!(asked, "/dispatch hl.dsp.window.close()");
    assert_eq!(taken, DispatchResult::Success);

    let (Ok(refused), _asked) =
      fake_socket(b"error: keyword can't work with non-legacy parsers", |at| {
        LocalCompositor::run(dispatch_at(at, "/keyword general:gaps_in 0"))
      })?;

    assert!(matches!(refused, DispatchResult::Failure(_)), "{refused:?}");

    Ok(())
  }

  #[test]
  fn nobody_listening_is_a_failure_rather_than_an_answer() -> Result<(), Failure> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("compositor-nobody"),
    )?;
    let at = folder.join("compositor-nobody.sock");
    let asked = LocalCompositor::run(ask_at(&at, Layers));

    assert!(
      matches!(
        asked,
        Err(HyprctlError::Socket(
          Query::Layers,
          socket::SocketError::Unreachable(..)
        ))
      ),
      "{asked:?}"
    );

    Ok(())
  }
}
