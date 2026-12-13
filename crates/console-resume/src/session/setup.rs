//! A session keeps one setup per set of connected displays. Output IDs only
//! identify the current compositor's outputs and never go into the setup file.

use console_core_time::Duration;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use console_compositor::setup::{
  Mode, ModeMatch, Output, OutputFocus, OutputRule, OutputScale, Outputs, RefreshHertz,
  TouchUpdate, WorkspaceLocations, configure_outputs, workspace_selector,
};
use console_compositor::{DispatchResult, Operation, Script};
use console_core_atomic_writes::{Effect, Reader, Stored};
use console_core_never::Never;
use console_program_lifetime::Detached;
use console_waiting::Schedule;
use serde::{Deserialize, Serialize};

use super::{DisplayServices, Really};
use crate::Unresumed;

mod first_connection;

const SETUPS: &str = "setups.json";
const LOCK: &str = "setups.lock";
const SAMPLE_EVERY: Duration = Duration::from_secs(1);
const DISPLAY_WAIT: Duration = Duration::from_secs(2);
const DISPLAY_POLL: Duration = Duration::from_millis(100);

fn try_edit(services: &mut impl DisplayServices) -> Result<Option<std::fs::File>, Unresumed> {
  console_compositor::setup::try_edit()
    .run(services.compositor())
    .map_err(|fault| Unresumed::ApplyingSetup(fault.to_string()))
}

pub(super) fn edit(services: &mut impl DisplayServices) -> Result<std::fs::File, Unresumed> {
  let Ok(patience) = Schedule::asking_every(DISPLAY_WAIT, DISPLAY_POLL);
  let Ok(mut clock) = services.waiting_clock();
  let editing =
    console_waiting::until_some_handed_result(patience, services, try_edit).run(&mut clock)?;

  editing
    .ok_or_else(|| Unresumed::ApplyingSetup("another display change is in progress".to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Display {
  make: super::SavedText,
  model: super::SavedText,
  serial: super::SavedText,
  connector: Option<super::SavedText>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, from = "f64", into = "f64")]
struct SavedRefresh(RefreshHertz);

impl From<f64> for SavedRefresh {
  fn from(value: f64) -> Self {
    Self(RefreshHertz(value))
  }
}

impl From<SavedRefresh> for f64 {
  fn from(SavedRefresh(RefreshHertz(value)): SavedRefresh) -> Self {
    value
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, from = "f64", into = "f64")]
struct SavedScale(OutputScale);

impl From<f64> for SavedScale {
  fn from(value: f64) -> Self {
    Self(OutputScale(value))
  }
}

impl From<SavedScale> for f64 {
  fn from(SavedScale(OutputScale(value)): SavedScale) -> Self {
    value
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Geometry {
  mode: (i64, i64),
  refresh: SavedRefresh,
  position: (i64, i64),
  scale: SavedScale,
  transform: i64,
  mirror: Option<Display>,
}

enum Agreement {
  Same,
  Different,
}

impl From<bool> for Agreement {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

enum ModeValidity {
  Valid,
  Invalid,
}

impl From<bool> for ModeValidity {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

impl Geometry {
  fn matches(&self, actual: &Self) -> Result<Agreement, Never> {
    let saved_mode = Mode {
      size: self.mode,
      refresh: self.refresh.0,
    };
    let actual_mode = Mode {
      size: actual.mode,
      refresh: actual.refresh.0,
    };

    let Ok(agreement) = saved_mode.matches(actual_mode);
    let same = agreement == ModeMatch::Same
      && self.position == actual.position
      && self.scale == actual.scale
      && self.transform == actual.transform
      && self.mirror == actual.mirror;
    Ok(Agreement::from(same))
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub(super) enum Focus {
  Focused,
  #[default]
  Unfocused,
}

impl From<bool> for Focus {
  fn from(focused: bool) -> Self {
    match focused {
      true => Self::Focused,
      false => Self::Unfocused,
    }
  }
}

impl From<Focus> for bool {
  fn from(focus: Focus) -> Self {
    matches!(focus, Focus::Focused)
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Screen {
  display: Display,
  geometry: Geometry,
  #[serde(default)]
  specifications: first_connection::Specifications,
  active: Option<String>,
  focused: Focus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
struct ScreenList(Vec<Screen>);

impl<'de> Deserialize<'de> for ScreenList {
  fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    decoder.deserialize_seq(ScreenSequence)
  }
}

struct ScreenSequence;

impl<'de> serde::de::Visitor<'de> for ScreenSequence {
  type Value = ScreenList;

  fn expecting(&self, message: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    message.write_str("a list of displays within the session file limit")
  }

  fn visit_seq<A: serde::de::SeqAccess<'de>>(
    self,
    mut input: A,
  ) -> Result<Self::Value, A::Error> {
    const LIMIT: u32 = console_core_atomic_writes::MAX_TEXT_BYTES / 2;
    let mut screens = Vec::new();

    for _ in 0..LIMIT {
      let next = input.next_element()?;

      match next {
        Some(screen) => screens.push(screen),
        None => return Ok(ScreenList(screens)),
      }
    }

    let extra = input.next_element::<serde::de::IgnoredAny>()?;

    match extra {
      Some(serde::de::IgnoredAny) => Err(serde::de::Error::custom(
        "too many displays in the session setup",
      )),
      None => Ok(ScreenList(screens)),
    }
  }
}

impl std::ops::Deref for ScreenList {
  type Target = [Screen];

  fn deref(&self) -> &[Screen] {
    &self.0
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
  screens: ScreenList,
  workspaces: BTreeMap<String, Display>,
}

pub(super) struct Live {
  outputs: Vec<(Display, Output)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Topology(Vec<(Display, String, i64)>);

impl Live {
  pub(super) fn read(services: &mut impl DisplayServices) -> Result<Self, Unresumed> {
    let outputs = console_compositor::ask(Outputs).run(services.compositor())?;

    let Ok(live) = Self::from_outputs(outputs);
    Ok(live)
  }

  fn from_outputs(outputs: Vec<Output>) -> Result<Self, Never> {
    let mut displays: Vec<_> = outputs
      .iter()
      .map(|output| {
        let same_panel = |other: &&Output| {
          (
            other.make.as_str(),
            other.model.as_str(),
            other.serial.as_str(),
          ) == (
            output.make.as_str(),
            output.model.as_str(),
            output.serial.as_str(),
          )
        };
        let serial = output.serial.trim();
        let unique = !serial.is_empty()
          && serial != "0"
          && outputs.iter().filter(same_panel).nth(1).is_none();
        Display {
          make: super::SavedText(output.make.clone()),
          model: super::SavedText(output.model.clone()),
          serial: super::SavedText(output.serial.clone()),
          connector: (!unique).then(|| super::SavedText(output.connector.clone())),
        }
      })
      .zip(outputs.iter().cloned())
      .collect();
    displays.sort_by(|(a, _), (b, _)| a.cmp(b));

    Ok(Self { outputs: displays })
  }

  pub(super) fn topology(&self) -> Result<Topology, Never> {
    Ok(Topology(
      self
        .outputs
        .iter()
        .map(|(display, output)| (display.clone(), output.connector.clone(), output.id))
        .collect(),
    ))
  }

  fn displays(&self) -> Result<Displays, Never> {
    Ok(match self.outputs.as_slice() {
      [] => Displays::Missing,
      [_, ..] => Displays::Connected,
    })
  }

  fn output(&self, display: &Display) -> Result<Option<&Output>, Never> {
    Ok(
      self
        .outputs
        .iter()
        .find_map(|(identity, output)| bool::then_some(identity == display, output)),
    )
  }

  fn geometry(&self, output: &Output) -> Result<Geometry, Never> {
    let mirror = self
      .outputs
      .iter()
      .find(|(_, source)| Some(source.id) == output.mirror);

    Ok(Geometry {
      mode: output.mode,
      refresh: SavedRefresh(output.refresh),

      position: mirror.map_or(output.position, |(_, source)| source.position),
      scale: SavedScale(output.scale),
      transform: output.transform,
      mirror: mirror.map(|(display, _)| display.clone()),
    })
  }

  fn snapshot(&self, services: &mut impl DisplayServices) -> Result<Profile, Unresumed> {
    let locations = console_compositor::ask(WorkspaceLocations).run(services.compositor())?;
    let mut connectors = BTreeMap::new();

    for (display, output) in &self.outputs {
      let _first = connectors
        .entry(output.connector.as_str())
        .or_insert(display);
    }

    let workspaces = locations
      .into_iter()
      .filter_map(|location| {
        let display = connectors.get(location.connector.as_str())?;
        let workspace = location.workspace;
        let Ok(selector) = workspace_selector(workspace.id, &workspace.named);

        Some((selector, (*display).clone()))
      })
      .collect();
    let screens = self
      .outputs
      .iter()
      .map(|(display, output)| {
        let Ok(geometry) = self.geometry(output);
        let Ok(specifications) = first_connection::Specifications::of(output);

        Screen {
          display: display.clone(),
          geometry,
          specifications,
          active: output.active.as_ref().map(|workspace| {
            let Ok(selector) = workspace_selector(workspace.id, &workspace.named);
            selector
          }),
          focused: Focus::from(output.focused == OutputFocus::Focused),
        }
      })
      .collect();

    Ok(Profile {
      screens: ScreenList(screens),
      workspaces,
    })
  }
}

pub(super) fn read(at: &Path, files: &mut impl Reader) -> Result<Vec<Profile>, Unresumed> {
  let file = at.join(SETUPS);
  let Ok(stored) = console_core_atomic_writes::read(&file).run(files);

  match stored {
    Stored::Absent => Ok(Vec::new()),
    Stored::Failed(fault) => Err(Unresumed::Read(file, fault)),
    Stored::Text(text) => {
      serde_json::from_str(&text).map_err(|fault| Unresumed::Unparsed(file, fault))
    }
  }
}

pub(super) fn matching<'a>(
  profiles: &'a [Profile],
  live: &Live,
) -> Result<Option<&'a Profile>, Never> {
  Ok(
    profiles
      .iter()
      .find(|profile| matches!(profile.matches(live), Ok(Agreement::Same))),
  )
}

enum Displays {
  Missing,
  Connected,
}

#[derive(Clone, Copy)]
pub(super) enum RecallMode {
  Remember,
  Recall,
}

#[derive(Default)]
pub(super) struct Watcher {
  last_sample: Option<Instant>,
  setup: SetupState,
  notifications: Vec<Detached>,
}

#[derive(Default)]
enum SetupState {
  #[default]
  Waiting,
  Settling(Topology),
  Active(Topology),
  RecallFailed(Topology),
}

enum Observation {
  Wait,
  Activate(Topology),
  Save,
}

impl SetupState {
  fn observe(&mut self, topology: Topology) -> Result<Observation, Never> {
    let same = match &*self {
      Self::Waiting => None,
      Self::Settling(previous) | Self::Active(previous) | Self::RecallFailed(previous) => {
        (*previous == topology).then_some(())
      }
    };

    Ok(match (&*self, same) {
      (Self::Settling(_), Some(())) => Observation::Activate(topology),
      (Self::Active(_), Some(())) => Observation::Save,
      (Self::RecallFailed(_), Some(())) => Observation::Wait,
      (Self::Waiting, _) | (_, None) => {
        *self = Self::Settling(topology);
        Observation::Wait
      }
    })
  }
}

impl Watcher {
  pub(super) fn changed(&mut self) -> Result<(), Never> {
    self.setup = SetupState::Waiting;
    Ok(())
  }

  pub(super) fn step(
    &mut self,
    now: Instant,
    at: &Path,
    really: Really,
    recall: RecallMode,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let since_sample = self
      .last_sample
      .map_or(SAMPLE_EVERY, |last| now.duration_since(last));

    match since_sample.cmp(&SAMPLE_EVERY) {
      Ordering::Less => return Ok(()),
      Ordering::Equal | Ordering::Greater => {}
    }

    self.last_sample = Some(now);
    let Ok(notifications) =
      console_program_lifetime::reap(std::mem::take(&mut self.notifications))
        .run(services.children());
    self.notifications = notifications;

    let available_edit = try_edit(services)?;
    let editing = match available_edit {
      Some(available) => available,
      None => return Ok(()),
    };
    let live = Live::read(services)?;
    let Ok(displays) = live.displays();

    match displays {
      Displays::Missing => {
        let Ok(()) = self.changed();
        return Ok(());
      }
      Displays::Connected => {}
    }

    let Ok(current_topology) = live.topology();
    let Ok(observed) = self.setup.observe(current_topology);

    match (observed, recall) {
      (Observation::Wait, _) => return Ok(()),
      (Observation::Activate(topology), RecallMode::Recall) => {
        let profiles = read(at, services.files())?;
        let recalled = self.activate(at, really, &profiles, live, editing, services);

        return match recalled {
          Ok(()) => {
            self.setup = SetupState::Active(topology);

            Ok(())
          }
          Err(fault) => {
            self.setup = SetupState::RecallFailed(topology);

            Err(fault)
          }
        };
      }
      (Observation::Activate(topology), RecallMode::Remember) => {
        self.setup = SetupState::Active(topology);
      }
      (Observation::Save, _) => {}
    }

    match really {
      Really::Truly => save(at, &live, services),
      Really::Simulated => Ok(()),
    }
  }

  fn activate(
    &mut self,
    at: &Path,
    really: Really,
    profiles: &[Profile],
    live: Live,
    editing: std::fs::File,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let Ok(profile) = matching(profiles, &live);

    match (profile, really) {
      (Some(saved), _) => saved.recall(&live, really, services),
      (None, Really::Simulated) => Ok(()),
      (None, Really::Truly) => {
        let (current, notices) = first_connection::prepare(profiles, live, services)?;
        save(at, &current, services)?;
        drop(editing);

        for notice in notices {
          let Ok(child) = first_connection::notify(notice, services);
          self.notifications.extend(child);
        }

        Ok(())
      }
    }
  }
}

pub(super) fn save(
  at: &Path,
  live: &Live,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  let Ok(displays) = live.displays();

  match displays {
    Displays::Missing => return Err(Unresumed::NoDisplays),
    Displays::Connected => {}
  }

  console_core_atomic_writes::filesystem::create_folders(at)
    .run(services.files())
    .map_err(|fault| Unresumed::Making(at.to_owned(), fault))?;
  let lock = at.join(LOCK);
  let guard = console_core_atomic_writes::open_lock_file(&lock)
    .run(services.files())
    .map_err(|fault| Unresumed::Making(lock.clone(), fault))?;
  console_core_state_machine::portable::Effect::run(
    console_core_atomic_writes::filesystem::lock(),
    &mut &guard,
  )
  .map_err(|fault| Unresumed::Unsaid(lock.display().to_string(), fault))?;

  let mut profiles = read(at, services.files())?;
  let current = live.snapshot(services)?;

  match profiles
    .iter()
    .position(|profile| matches!(profile.matches(live), Ok(Agreement::Same)))
  {
    Some(previous) => {
      match Agreement::from(profiles.get(previous) == Some(&current)) {
        Agreement::Same => {
          return Ok(());
        }
        Agreement::Different => {}
      }

      profiles = profiles
        .into_iter()
        .enumerate()
        .filter_map(|(index, profile)| bool::then_some(index != previous, profile))
        .collect();
    }
    ::core::option::Option::None => {}
  }

  profiles.push(current);

  let live_read = Live::read(services)?;

  let Ok(observed) = live_read.topology();
  let Ok(expected) = live.topology();

  match Agreement::from(observed == expected) {
    Agreement::Different => {
      return Err(Unresumed::DisplaysChanged);
    }
    Agreement::Same => {}
  }

  let file = at.join(SETUPS);
  let bytes =
    serde_json::to_vec(&profiles).map_err(|fault| Unresumed::Unparsed(file.clone(), fault))?;
  console_core_atomic_writes::whole(&file, &bytes)
    .run(services.files())
    .map_err(Unresumed::Unwritten)
}

impl Profile {
  fn matches(&self, live: &Live) -> Result<Agreement, Never> {
    let same = self
      .screens
      .iter()
      .map(|screen| &screen.display)
      .eq(live.outputs.iter().map(|(display, _)| display));
    Ok(Agreement::from(same))
  }

  pub(super) fn workspace_outputs<'a>(
    &'a self,
    live: &'a Live,
  ) -> Result<BTreeMap<&'a str, &'a str>, Never> {
    Ok(
      self
        .workspaces
        .iter()
        .filter_map(|(workspace, display)| {
          let Ok(found) = live.output(display);
          let output = found?;
          Some((workspace.as_str(), output.connector.as_str()))
        })
        .collect(),
    )
  }

  pub(super) fn recall(
    &self,
    live: &Live,
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    self.apply_displays(live, really, services)?;
    let current = Live::read(services)?;

    self.apply_workspaces(&current, really, services)
  }

  pub(super) fn apply_displays(
    &self,
    live: &Live,
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let mut rules = Vec::new();

    for screen in self.screens.iter() {
      let output = {
        let Ok(optional_output) = live.output(&screen.display);

        match optional_output {
          Some(matched_output) => matched_output,
          ::core::option::Option::None => continue,
        }
      };

      let geometry = &screen.geometry;

      let Ok(actual) = live.geometry(output);
      let Ok(agreement) = geometry.matches(&actual);

      match agreement {
        Agreement::Same => continue,
        Agreement::Different => {}
      }

      match ModeValidity::from(
        geometry.mode.0 > 0
          && geometry.mode.1 > 0
          && f64::from(geometry.refresh).is_finite()
          && f64::from(geometry.refresh) > 0.0
          && f64::from(geometry.scale).is_finite()
          && f64::from(geometry.scale) > 0.0
          && (0..=7).contains(&geometry.transform),
      ) {
        ModeValidity::Invalid => {
          return Err(Unresumed::ApplyingSetup(format!(
            "the saved display mode for {} is invalid",
            output.connector
          )));
        }
        ModeValidity::Valid => {}
      }

      let mirror = geometry
        .mirror
        .as_ref()
        .and_then(|display| {
          let Ok(found) = live.output(display);
          found
        })
        .map(|source| source.connector.as_str());
      rules.push(OutputRule {
        connector: &output.connector,
        mode: geometry.mode,
        refresh: geometry.refresh.0,
        position: geometry.position,
        scale: geometry.scale.0,
        transform: geometry.transform,
        mirror,
        touch: TouchUpdate::from(
          output.connector.starts_with("eDP-") && output.transform != geometry.transform,
        ),
      });
    }

    match rules.as_slice() {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let duplicated: BTreeSet<_> = rules.iter().filter_map(|rule| rule.mirror).collect();
    let (sources, remaining): (Vec<_>, Vec<_>) = rules
      .iter()
      .copied()
      .partition(|rule| rule.mirror.is_none() && duplicated.contains(rule.connector));

    match sources.as_slice() {
      [_, ..] => {
        let Ok(script) = configure_outputs(&sources);
        apply(&script, really, services)?;

        match really {
          Really::Truly => {
            self.wait_for_outputs(services, |current| {
              let ready: BTreeSet<_> = current
                .outputs
                .iter()
                .filter(|(_, output)| output.mirror.is_none())
                .map(|(_, output)| output.connector.as_str())
                .collect();

              sources
                .iter()
                .all(|source| ready.contains(source.connector))
            })?;
          }
          Really::Simulated => {}
        }
      }
      [] => {}
    }

    let Ok(script) = configure_outputs(&remaining);
    apply(&script, really, services)?;

    match really {
      Really::Simulated => return Ok(()),
      Really::Truly => {}
    }

    self.wait_for_outputs(services, |current| {
      self.screens.iter().all(|screen| {
        let Ok(found) = current.output(&screen.display);
        found.is_some_and(|output| {
          let Ok(observed) = current.geometry(output);

          matches!(screen.geometry.matches(&observed), Ok(Agreement::Same))
        })
      })
    })
  }

  fn wait_for_outputs(
    &self,
    services: &mut impl DisplayServices,
    ready: impl Fn(&Live) -> bool,
  ) -> Result<(), Unresumed> {
    let Ok(patience) = Schedule::asking_every(DISPLAY_WAIT, DISPLAY_POLL);
    let Ok(mut clock) = services.waiting_clock();
    let Ok(ready_2) = console_waiting::until_some_handed(patience, services, |host| {
      let current = match Live::read(host) {
        Ok(current) => current,
        Err(fault) => return Ok(Some(Err(fault))),
      };

      match self.matches(&current) {
        Ok(Agreement::Different) => {
          return Ok(Some(Err(Unresumed::DisplaysChanged)));
        }
        Ok(Agreement::Same) => {}
      }

      Ok(ready(&current).then_some(Ok(())))
    })
    .run(&mut clock);

    match ready_2 {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => Err(Unresumed::ApplyingSetup(
        "the displays did not reach the saved layout".to_owned(),
      )),
    }
  }

  pub(super) fn apply_workspaces(
    &self,
    live: &Live,
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    match self.matches(live) {
      Ok(Agreement::Different) => {
        return Err(Unresumed::DisplaysChanged);
      }
      Ok(Agreement::Same) => {}
    }

    let locations = console_compositor::ask(WorkspaceLocations).run(services.compositor())?;
    let located: BTreeMap<_, _> = locations
      .iter()
      .map(|location| {
        let workspace = &location.workspace;
        let Ok(selector) = workspace_selector(workspace.id, &workspace.named);
        (selector, location.connector.as_str())
      })
      .collect();
    let mut operations = Vec::new();

    for (workspace, display) in &self.workspaces {
      let Ok(found) = live.output(display);

      match (located.get(workspace), found) {
        (Some(connector), Some(output)) => {
          match (connector.cmp(&output.connector.as_str()), &output.mirror) {
            (Ordering::Less | Ordering::Greater, None) => {
              operations.push(Operation::MoveWorkspaceToOutput {
                workspace,
                output: &output.connector,
              })
            }
            (Ordering::Equal, _) | (_, Some(_)) => {}
          }
        }
        (Some(_) | None, None) | (None, Some(_)) => {}
      }
    }

    let Ok(workspace_moves) = console_core_number_conversion::fixed_index(operations.len());

    for screen in self.screens.iter() {
      let (active, output) = {
        let Ok(found) = live.output(&screen.display);
        let outcome_active = (&screen.active, found);

        match outcome_active {
          (Some(matched_active), Some(matched_output)) => (matched_active, matched_output),
          (::core::option::Option::None, _) | (_, ::core::option::Option::None) => continue,
        }
      };

      match &output.mirror {
        Some(_source) => continue,
        None => {}
      }

      let visible = output.active.as_ref().map(|workspace| {
        let Ok(selector) = workspace_selector(workspace.id, &workspace.named);
        selector
      });

      match (workspace_moves, visible.as_ref().cmp(&Some(active))) {
        (0, Ordering::Equal) => {
          continue;
        }
        (1.., _) | (_, Ordering::Less | Ordering::Greater) => {}
      }

      match located.get(active) {
        None => {
          operations.push(Operation::FocusMonitor(&output.connector));
        }
        Some(_connector) => {}
      }

      operations.push(Operation::FocusWorkspace(active));
    }

    let focused = self
      .screens
      .iter()
      .find(|screen| screen.focused == Focus::Focused)
      .and_then(|screen| {
        let Ok(found) = live.output(&screen.display);
        found
      });

    match focused {
      Some(output) => {
        let needs_focus = !operations.is_empty() || output.focused == OutputFocus::Unfocused;
        operations.extend(bool::then_some(
          needs_focus,
          Operation::FocusMonitor(&output.connector),
        ));
      }
      None => {}
    }

    match operations.as_slice() {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let Ok(script) = Script::operations(&operations);
    apply(&script, really, services)
  }
}

fn apply(
  script: &Script,
  really: Really,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  match really {
    Really::Simulated => {
      println!("{script}");
      return Ok(());
    }
    Really::Truly => {}
  }

  let Ok(result) = script.run().run(services.compositor());

  match result {
    DispatchResult::Success => Ok(()),
    DispatchResult::Failure(fault) => Err(Unresumed::ApplyingSetup(fault)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failed_recall_waits_for_an_output_change_before_trying_again() {
    let mut watcher = Watcher::default();
    let Ok(first) = watcher.setup.observe(Topology(Vec::new()));
    let Ok(stable) = watcher.setup.observe(Topology(Vec::new()));

    assert!(matches!(first, Observation::Wait));
    assert!(matches!(stable, Observation::Activate(_)));

    watcher.setup = SetupState::RecallFailed(Topology(Vec::new()));
    let Ok(unchanged) = watcher.setup.observe(Topology(Vec::new()));
    assert!(matches!(unchanged, Observation::Wait));

    let Ok(()) = watcher.changed();
    let Ok(changed) = watcher.setup.observe(Topology(Vec::new()));
    let Ok(stable_again) = watcher.setup.observe(Topology(Vec::new()));
    assert!(matches!(changed, Observation::Wait));
    assert!(matches!(stable_again, Observation::Activate(_)));
  }
}
