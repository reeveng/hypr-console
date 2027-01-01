//! A session keeps one setup per set of connected displays. Output IDs only
//! identify the current compositor's outputs and never go into the setup file.

use console_core_iteration::reject::*;
use console_core_time::{Duration, ElapsedTime};
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use console_compositor::native;
use console_compositor::setup::{
  Mode, ModeMatch, Output, OutputFocus, OutputRule, OutputScale, Outputs, RefreshHertz,
  TouchUpdate, WorkspaceLocations, configure_output, configure_outputs, workspace_selector,
};
use console_compositor::socket::Connection;
use console_compositor::{DispatchResult, Operation, Script};
use console_operating_system_atomic_writes::{Effect, Reader, Stored};
use console_core_never::Never;
use console_program_lifetime::Detached;
use console_operating_system_waiting::Schedule;
use serde::{Deserialize, Serialize};

use super::{DisplayServices, Really};
use crate::Unresumed;
use crate::{FileFailure, ProcessFailure, SetupFailure};

pub mod configuration;
mod first_connection;

const SETUPS: &str = "setups.json";
const LOCK: &str = "setups.lock";
const SAMPLE_EVERY: Duration = Duration::from_secs(1);
const DISPLAY_WAIT: Duration = Duration::from_secs(2);
const DISPLAY_POLL: Duration = Duration::from_millis(100);

fn try_edit(services: &mut impl DisplayServices) -> Result<Option<std::fs::File>, Unresumed> {
  console_compositor::setup::try_edit()
    .run(services.compositor())
    .map_err(|fault| Unresumed::Setup(SetupFailure::ApplyingSetup(fault.to_string())))
}

pub(super) fn edit(services: &mut impl DisplayServices) -> Result<std::fs::File, Unresumed> {
  let Ok(patience) = Schedule::asking_every(DISPLAY_WAIT, DISPLAY_POLL);
  let Ok(mut clock) = services.waiting_clock();
  let editing =
    console_operating_system_waiting::until_some_handed_result(patience, services, try_edit).run(&mut clock)?;

  editing.ok_or_else(|| {
    Unresumed::Setup(SetupFailure::ApplyingSetup(
      "another display change is in progress".to_owned(),
    ))
  })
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

enum RuleScope {
  Changes,
  Layout,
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
  fn mode_match(&self, actual: &Self) -> Result<ModeMatch, Never> {
    let saved_mode = Mode {
      size: self.mode,
      refresh: self.refresh.0,
    };
    let actual_mode = Mode {
      size: actual.mode,
      refresh: actual.refresh.0,
    };

    saved_mode.matches(actual_mode)
  }

  #[doc = "The native compositor requires an exact mode even when only scale or position changes."]
  fn native_refresh(&self, actual: &Self) -> Result<RefreshHertz, Never> {
    Ok(match self.mode_match(actual) {
      Ok(ModeMatch::Same) => actual.refresh.0,
      Ok(ModeMatch::Different) => self.refresh.0,
    })
  }

  fn matches(&self, actual: &Self, applied: Option<OutputScale>) -> Result<Agreement, Never> {
    let Ok(agreement) = self.mode_match(actual);
    let same = (
      &agreement,
      &self.position,
      applied.map_or(self.scale, SavedScale),
      &self.transform,
      &self.mirror,
    ) == (
      &ModeMatch::Same,
      &actual.position,
      actual.scale,
      &actual.transform,
      &actual.mirror,
    );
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
    const LIMIT: u32 = console_operating_system_atomic_writes::MAX_TEXT_BYTES / 2;
    bounded_sequence::<_, _, LIMIT>(decoder).map(Self)
  }
}

fn bounded_sequence<'de, D, T, const LIMIT: u32>(decoder: D) -> Result<Vec<T>, D::Error>
where
  D: serde::Deserializer<'de>,
  T: Deserialize<'de>,
{
  decoder.deserialize_seq(Sequence::<T, LIMIT>(std::marker::PhantomData))
}

struct Sequence<T, const LIMIT: u32>(std::marker::PhantomData<T>);

impl<'de, T: Deserialize<'de>, const LIMIT: u32> serde::de::Visitor<'de> for Sequence<T, LIMIT> {
  type Value = Vec<T>;

  fn expecting(&self, message: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(message, "at most {LIMIT} entries")
  }

  fn visit_seq<A: serde::de::SeqAccess<'de>>(
    self,
    mut input: A,
  ) -> Result<Self::Value, A::Error> {
    let mut entries = Vec::new();

    for _ in 0..LIMIT {
      let next = input.next_element()?;

      match next {
        Some(entry) => entries.push(entry),
        None => return Ok(entries),
      }
    }

    let extra = input.next_element::<serde::de::IgnoredAny>()?;

    match extra {
      Some(serde::de::IgnoredAny) => Err(serde::de::Error::custom(
        "too many entries in the session setup",
      )),
      None => Ok(entries),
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
        let unique = match serial {
          "" | "0" => false,
          _ => outputs
            .iter()
            .reject(|item| !same_panel(item))
            .nth(1)
            .is_none(),
        };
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
      [] => Displays::Absent,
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
      .flat_map(|location| {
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
  match configuration::read(at, files)? {
    Some(configuration) => return Ok(configuration.displays),
    None => {}
  }
  let file = at.join(SETUPS);
  let Ok(stored) = console_operating_system_atomic_writes::read(&file).run(files);

  match stored {
    Stored::Absent => Ok(Vec::new()),
    Stored::Failed(fault) => Err(Unresumed::File(FileFailure::Read(file, fault))),
    Stored::Text(text) => serde_json::from_str(&text)
      .map_err(|fault| Unresumed::File(FileFailure::Unparsed(file, fault))),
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
  Absent,
  Connected,
}

#[derive(Clone, Copy)]
pub(super) enum RecallMode {
  Remember,
  Recall,
}

#[derive(Default)]
pub(super) struct Watcher {
  saved: Option<Profile>,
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

pub(super) struct WatchPolicy<'a> {
  pub at: &'a Path,
  pub really: Really,
  pub recall: RecallMode,
}

struct Sample {
  live: Live,
  editing: std::fs::File,
}

impl SetupState {
  fn after_recall(
    &mut self,
    topology: Topology,
    result: Result<(), Unresumed>,
  ) -> Result<(), Unresumed> {
    match result {
      Ok(()) => {
        *self = Self::Active(topology);
        Ok(())
      }
      Err(fault) => {
        *self = Self::RecallFailed(topology);
        Err(fault)
      }
    }
  }

  fn previous(&self) -> Result<Option<&Topology>, Never> {
    Ok(match self {
      Self::Waiting => None,
      Self::Settling(previous) | Self::Active(previous) | Self::RecallFailed(previous) => {
        Some(previous)
      }
    })
  }

  fn observe(&mut self, topology: Topology) -> Result<Observation, Never> {
    let Ok(previous) = self.previous();
    let same = (previous == Some(&topology)).then_some(());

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
  pub(super) fn invalidate_snapshot(&mut self) -> Result<(), Never> {
    self.saved = None;
    Ok(())
  }

  pub(super) fn changed(&mut self) -> Result<(), Never> {
    let Ok(()) = self.invalidate_snapshot();
    self.setup = SetupState::Waiting;
    Ok(())
  }

  pub(super) fn step(
    &mut self,
    now: Instant,
    policy: WatchPolicy<'_>,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let since_sample = self
      .last_sample
      .map_or(SAMPLE_EVERY, |last| now.time_since_or_zero(last));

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

    match available_edit {
      Some(editing) => self.sample(policy, editing, services),
      None => Ok(()),
    }
  }

  fn sample(
    &mut self,
    policy: WatchPolicy<'_>,
    editing: std::fs::File,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let live = Live::read(services)?;
    let Ok(displays) = live.displays();

    match displays {
      Displays::Absent => {
        let Ok(()) = self.changed();

        return Ok(());
      }
      Displays::Connected => {}
    }

    match (&self.setup, policy.really) {
      (SetupState::Waiting, Really::Truly) => match refresh(policy.at, services) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("saving initial OS configuration: {fault}"),
      },
      _ => {}
    }
    let Ok(current_topology) = live.topology();
    let Ok(observed) = self.setup.observe(current_topology);

    self.respond(observed, policy, Sample { live, editing }, services)
  }

  fn respond(
    &mut self,
    observed: Observation,
    policy: WatchPolicy<'_>,
    sample: Sample,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    match (observed, policy.recall) {
      (Observation::Wait, _) => return Ok(()),
      (Observation::Activate(topology), RecallMode::Recall) => {
        let Ok(()) = self.invalidate_snapshot();
        let profiles = read(policy.at, services.files())?;
        let recalled = self.activate(policy, &profiles, sample, services);

        return self.setup.after_recall(topology, recalled);
      }
      (Observation::Activate(topology), RecallMode::Remember) => {
        self.setup = SetupState::Active(topology);
      }
      (Observation::Save, _) => {}
    }

    match policy.really {
      Really::Truly => self.remember(policy.at, &sample.live, services),
      Really::Simulated => Ok(()),
    }
  }

  #[doc = "Compare the small live snapshot first. Invalidate after a checkpoint or a connector change, and cache only a successful publication."]
  fn remember(
    &mut self,
    at: &Path,
    live: &Live,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let current = live.snapshot(services)?;

    match Agreement::from(self.saved.as_ref() == Some(&current)) {
      Agreement::Same => return Ok(()),
      Agreement::Different => {}
    }

    persist(at, live, current.clone(), services)?;
    self.saved = Some(current);

    Ok(())
  }

  fn activate(
    &mut self,
    policy: WatchPolicy<'_>,
    profiles: &[Profile],
    sample: Sample,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let Ok(profile) = matching(profiles, &sample.live);

    match (profile, policy.really) {
      (Some(saved), _) => saved.recall(&sample.live, policy.really, services),
      (None, Really::Simulated) => Ok(()),
      (None, Really::Truly) => self.first_connection(policy.at, profiles, sample, services),
    }
  }

  fn first_connection(
    &mut self,
    at: &Path,
    profiles: &[Profile],
    sample: Sample,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let (current, notices) = first_connection::prepare(profiles, sample.live, services)?;
    self.remember(at, &current, services)?;
    drop(sample.editing);

    for notice in notices {
      let Ok(child) = first_connection::notify(notice, services);
      self.notifications.extend(child);
    }

    Ok(())
  }
}

pub(super) fn save(
  at: &Path,
  live: &Live,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  let Ok(displays) = live.displays();

  match displays {
    Displays::Absent => return Err(Unresumed::Setup(SetupFailure::NoDisplays)),
    Displays::Connected => {}
  }

  let current = live.snapshot(services)?;
  persist(at, live, current, services)
}

fn persist(
  at: &Path,
  live: &Live,
  current: Profile,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  let _guard = lock_setups(at, services)?;
  let profiles = read(at, services.files())?;

  update_profile(at, live, profiles, current, services)
}

#[doc = "After a successful compositor query, refresh portable settings without replacing the stored layout during a hotplug or before recall."]
pub(super) fn refresh(at: &Path, services: &mut impl DisplayServices) -> Result<(), Unresumed> {
  let _guard = lock_setups(at, services)?;
  let profiles = read(at, services.files())?;
  configuration::publish(at, profiles, services)
}

fn lock_setups(
  at: &Path,
  services: &mut impl DisplayServices,
) -> Result<std::fs::File, Unresumed> {
  console_operating_system_atomic_writes::filesystem::create_folders(at)
    .run(services.files())
    .map_err(|fault| Unresumed::File(FileFailure::Making(at.to_owned(), fault)))?;
  let lock = at.join(LOCK);
  let guard = console_operating_system_atomic_writes::open_lock_file(&lock)
    .run(services.files())
    .map_err(|fault| Unresumed::File(FileFailure::Making(lock.clone(), fault)))?;
  console_core_state_machine::portable::Effect::run(
    console_operating_system_atomic_writes::filesystem::try_lock(),
    &mut &guard,
  )
  .map_err(|fault| {
    Unresumed::Process(ProcessFailure::Unsaid(
      lock.display().to_string(),
      fault.into(),
    ))
  })?;

  Ok(guard)
}

fn update_profile(
  at: &Path,
  live: &Live,
  mut profiles: Vec<Profile>,
  current: Profile,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  match profiles
    .iter()
    .position(|profile| matches!(profile.matches(live), Ok(Agreement::Same)))
  {
    Some(previous) => {
      match Agreement::from(profiles.get(previous) == Some(&current)) {
        Agreement::Same => {
          return configuration::publish(at, profiles, services);
        }
        Agreement::Different => {}
      }

      profiles = profiles
        .into_iter()
        .enumerate()
        .flat_map(|(index, profile)| bool::then_some(index != previous, profile))
        .collect();
    }
    ::core::option::Option::None => {}
  }

  profiles.push(current);

  publish_profiles(at, live, profiles, services)
}

fn publish_profiles(
  at: &Path,
  live: &Live,
  profiles: Vec<Profile>,
  services: &mut impl DisplayServices,
) -> Result<(), Unresumed> {
  let live_read = Live::read(services)?;

  let Ok(observed) = live_read.topology();
  let Ok(expected) = live.topology();

  match Agreement::from(observed == expected) {
    Agreement::Different => {
      return Err(Unresumed::Setup(SetupFailure::DisplaysChanged));
    }
    Agreement::Same => {}
  }

  configuration::publish(at, profiles, services)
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
        .flat_map(|(workspace, display)| {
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
    let Ok(native) = services.compositor().native_control();

    match (really, native) {
      (Really::Truly, Some(endpoint)) => self.apply_native(live, &endpoint, services),
      (Really::Simulated, Some(_) | None) | (Really::Truly, None) => {
        let rules = self.display_rules(live, RuleScope::Changes)?;
        self.configure_hyprland(&rules, really, services)
      }
    }
  }

  fn apply_native(
    &self,
    live: &Live,
    endpoint: &Path,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let rules = self.display_rules(live, RuleScope::Layout)?;

    match rules.as_slice() {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let scales = configure_native(&rules, |changes| {
      native::LocalDatagrams::run(native::configure_outputs(endpoint, changes))
        .map_err(|fault| Unresumed::Setup(SetupFailure::ApplyingSetup(fault.to_string())))
    })?;
    self.wait_for_outputs(services, |current| self.layout_matches(current, &scales))
  }

  fn display_rules<'a>(
    &self,
    live: &'a Live,
    scope: RuleScope,
  ) -> Result<Vec<(i64, OutputRule<'a>)>, Unresumed> {
    self.ensure_connected(live)?;

    match self.layout_matches(live, &BTreeMap::new()) {
      Ok(Agreement::Same) => return Ok(Vec::new()),
      Ok(Agreement::Different) => {}
    }

    let mut rules = Vec::new();

    for (screen, (_, output)) in self.screens.iter().zip(&live.outputs) {
      let rule = screen.rule(live, output, &scope)?;
      rules.extend(rule);
    }

    Ok(rules)
  }

  fn configure_hyprland(
    &self,
    rules: &[(i64, OutputRule<'_>)],
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    match rules {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let Ok((sources, remaining)) = mirror_sources(rules);
    self.configure_sources(&sources, really, services)?;
    let Ok(script) = configure_outputs(&remaining);
    apply(&script, really, services)?;

    match really {
      Really::Simulated => Ok(()),
      Really::Truly => {
        let scales = BTreeMap::new();
        self.wait_for_outputs(services, |current| self.layout_matches(current, &scales))
      }
    }
  }

  fn configure_sources(
    &self,
    sources: &[OutputRule<'_>],
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    match sources {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let Ok(script) = configure_outputs(sources);
    apply(&script, really, services)?;

    match really {
      Really::Simulated => Ok(()),
      Really::Truly => self.wait_for_outputs(services, |current| {
        let ready: BTreeSet<_> = current
          .outputs
          .iter()
          .reject(|(_, output)| output.mirror.is_some())
          .map(|(_, output)| output.connector.as_str())
          .collect();

        let available = sources
          .iter()
          .all(|source| ready.contains(source.connector));
        Ok(Agreement::from(available))
      }),
    }
  }

  fn layout_matches(
    &self,
    current: &Live,
    scales: &BTreeMap<(i64, &str), OutputScale>,
  ) -> Result<Agreement, Never> {
    for screen in self.screens.iter() {
      let Ok(found) = current.output(&screen.display);
      let output = match found {
        Some(output) => output,
        None => return Ok(Agreement::Different),
      };
      let Ok(observed) = current.geometry(output);
      let applied = scales.get(&(output.id, output.connector.as_str())).copied();
      let Ok(agreement) = screen.geometry.matches(&observed, applied);

      match agreement {
        Agreement::Same => {}
        Agreement::Different => return Ok(Agreement::Different),
      }
    }

    Ok(Agreement::Same)
  }

  fn ensure_connected(&self, current: &Live) -> Result<(), Unresumed> {
    match self.matches(current) {
      Ok(Agreement::Different) => Err(Unresumed::Setup(SetupFailure::DisplaysChanged)),
      Ok(Agreement::Same) => Ok(()),
    }
  }

  fn wait_for_outputs(
    &self,
    services: &mut impl DisplayServices,
    ready: impl Fn(&Live) -> Result<Agreement, Never>,
  ) -> Result<(), Unresumed> {
    let Ok(patience) = Schedule::asking_every(DISPLAY_WAIT, DISPLAY_POLL);
    let Ok(mut clock) = services.waiting_clock();
    let settled = console_operating_system_waiting::until_some_handed_result(
      patience,
      services,
      |host| -> Result<Option<()>, Unresumed> {
        let current = Live::read(host)?;
        self.ensure_connected(&current)?;

        let Ok(agreement) = ready(&current);
        Ok(match agreement {
          Agreement::Same => Some(()),
          Agreement::Different => None,
        })
      },
    )
    .run(&mut clock)?;

    settled.ok_or_else(|| {
      Unresumed::Setup(SetupFailure::ApplyingSetup(
        "the displays did not reach the saved layout".to_owned(),
      ))
    })
  }

  pub(super) fn apply_workspaces(
    &self,
    live: &Live,
    really: Really,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    self.ensure_connected(live)?;
    let locations = console_compositor::ask(WorkspaceLocations).run(services.compositor())?;
    let located: BTreeMap<_, _> = locations
      .iter()
      .map(|location| {
        let workspace = &location.workspace;
        let Ok(selector) = workspace_selector(workspace.id, &workspace.named);

        (selector, location.connector.as_str())
      })
      .collect();
    let Ok(mut operations) = self.workspace_moves(live, &located);
    let Ok(moves) = console_core_number_conversion::fixed_index(operations.len());

    for screen in self.screens.iter() {
      let Ok(()) = screen.focus(live, &located, moves, &mut operations);
    }

    let Ok(()) = self.restore_focus(live, &mut operations);

    match operations.as_slice() {
      [] => Ok(()),
      [_, ..] => {
        let Ok(script) = Script::operations(&operations);

        apply(&script, really, services)
      }
    }
  }

  fn workspace_moves<'a>(
    &'a self,
    live: &'a Live,
    located: &BTreeMap<String, &str>,
  ) -> Result<Vec<Operation<'a>>, Never> {
    let mut operations: Vec<Operation<'a>> = Vec::new();

    for (workspace, display) in &self.workspaces {
      let Ok(found) = live.output(display);

      match located
        .get(workspace)
        .zip(found.reject(|output| output.mirror.is_some()))
      {
        Some((connector, output)) => operations.extend(
          (*connector != output.connector).then_some(Operation::MoveWorkspaceToOutput {
            workspace: workspace.as_str(),
            output: output.connector.as_str(),
          }),
        ),
        None => {}
      }
    }

    Ok(operations)
  }

  fn restore_focus<'a>(
    &self,
    live: &'a Live,
    operations: &mut Vec<Operation<'a>>,
  ) -> Result<(), Never> {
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
        let needs_focus = !matches!(
          (
            operations.is_empty(),
            output.focused != OutputFocus::Unfocused
          ),
          (true, true)
        );
        operations
          .extend(needs_focus.then_some(Operation::FocusMonitor(output.connector.as_str())));
      }
      None => {}
    }

    Ok(())
  }
}

type AppliedScales<'a> = BTreeMap<(i64, &'a str), OutputScale>;

#[doc = "Reject unsupported mirrors before editing any output. Retain the whole percentages accepted by native commands for verification."]
fn configure_native<'a>(
  changes: &[(i64, OutputRule<'a>)],
  configure: impl FnOnce(&[(i64, OutputRule<'a>)]) -> Result<AppliedScales<'a>, Unresumed>,
) -> Result<AppliedScales<'a>, Unresumed> {
  match changes.iter().find_map(|(_, rule)| rule.mirror) {
    Some(source) => {
      return Err(Unresumed::Setup(SetupFailure::ApplyingSetup(format!(
        "the Console compositor cannot restore a mirror of {source}"
      ))));
    }
    None => {}
  }

  configure(changes)
}

fn mirror_sources<'a>(
  changes: &[(i64, OutputRule<'a>)],
) -> Result<(Vec<OutputRule<'a>>, Vec<OutputRule<'a>>), Never> {
  let rules = changes.iter().map(|(_, rule)| *rule);
  let duplicated: BTreeSet<_> = rules.clone().flat_map(|rule| rule.mirror).collect();
  Ok(rules.partition(|rule| {
    matches!(
      (&rule.mirror, duplicated.contains(rule.connector)),
      (None, true)
    )
  }))
}

impl Screen {
  #[doc = "Include every origin in the native layout because a neighbor's scale can move a matching output."]
  fn rule<'a>(
    &self,
    live: &'a Live,
    output: &'a Output,
    scope: &RuleScope,
  ) -> Result<Option<(i64, OutputRule<'a>)>, Unresumed> {
    let Ok(actual) = live.geometry(output);
    let Ok(refresh) = match scope {
      RuleScope::Layout => self.geometry.native_refresh(&actual),
      RuleScope::Changes => match self.geometry.matches(&actual, None) {
        Ok(Agreement::Same) => return Ok(None),
        Ok(Agreement::Different) => Ok(self.geometry.refresh.0),
      },
    };
    let rule = self.geometry.rule(live, output, refresh)?;
    Ok(Some((output.id, rule)))
  }

  fn focus<'a>(
    &'a self,
    live: &'a Live,
    located: &BTreeMap<String, &str>,
    moves: u64,
    operations: &mut Vec<Operation<'a>>,
  ) -> Result<(), Never> {
    let Ok(found) = live.output(&self.display);
    let enabled = found.reject(|output| output.mirror.is_some());
    let (active, output) = match self.active.as_ref().zip(enabled) {
      Some(target) => target,
      None => return Ok(()),
    };
    let visible = output.active.as_ref().map(|workspace| {
      let Ok(selector) = workspace_selector(workspace.id, &workspace.named);
      selector
    });

    match (moves, visible.as_ref().cmp(&Some(active))) {
      (0, Ordering::Equal) => return Ok(()),
      (1.., _) | (_, Ordering::Less | Ordering::Greater) => {}
    }

    operations.extend(
      (!located.contains_key(active))
        .then_some(Operation::FocusMonitor(output.connector.as_str())),
    );
    operations.push(Operation::FocusWorkspace(active));
    Ok(())
  }
}

impl Geometry {
  fn validity(&self) -> Result<ModeValidity, Never> {
    let dimensions = [self.mode.0, self.mode.1].into_iter().all(|size| size > 0);
    let rates = [f64::from(self.refresh), f64::from(self.scale)]
      .into_iter()
      .all(|value| matches!((value.is_finite(), value > 0.0), (true, true)));

    Ok(match ModeValidity::from(dimensions) {
      ModeValidity::Valid => match ModeValidity::from(rates) {
        ModeValidity::Valid => ModeValidity::from((0..=7).contains(&self.transform)),
        ModeValidity::Invalid => ModeValidity::Invalid,
      },
      ModeValidity::Invalid => ModeValidity::Invalid,
    })
  }

  fn rule<'a>(
    &self,
    live: &'a Live,
    output: &'a Output,
    refresh: RefreshHertz,
  ) -> Result<OutputRule<'a>, Unresumed> {
    let Ok(validity) = self.validity();

    match validity {
      ModeValidity::Invalid => {
        return Err(Unresumed::Setup(SetupFailure::ApplyingSetup(format!(
          "the saved display mode for {} is invalid",
          output.connector
        ))));
      }
      ModeValidity::Valid => {}
    }

    let mirror = self
      .mirror
      .as_ref()
      .and_then(|display| {
        let Ok(found) = live.output(display);

        found
      })
      .map(|source| source.connector.as_str());

    let Ok(touch) =
      TouchUpdate::for_transform(&output.connector, output.transform, self.transform);
    Ok(OutputRule {
      connector: &output.connector,
      mode: self.mode,
      refresh,
      position: self.position,
      scale: self.scale.0,
      transform: self.transform,
      mirror,
      touch,
    })
  }
}

fn apply_mode(
  rule: OutputRule<'_>,
  id: i64,
  services: &mut impl DisplayServices,
) -> Result<OutputScale, Unresumed> {
  let compositor = services.compositor();
  configure_output(rule, id)
    .run(compositor)
    .map(|applied| applied.scale)
    .map_err(|fault| Unresumed::Setup(SetupFailure::ApplyingSetup(fault.to_string())))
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
    DispatchResult::Failure(fault) => Err(Unresumed::Setup(SetupFailure::ApplyingSetup(fault))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn scale_restore_fixture() -> Result<(Profile, Vec<Output>), Box<dyn std::error::Error>> {
    let profile: Profile = serde_json::from_str(
      r#"{"screens":[
        {"display":{"make":"","model":"","serial":"","connector":"DP-1"},
         "geometry":{"mode":[800,480],"refresh":60,"position":[0,0],"scale":2,"transform":0},
         "focused":true},
        {"display":{"make":"","model":"","serial":"","connector":"DP-2"},
         "geometry":{"mode":[800,480],"refresh":60,"position":[800,0],"scale":1,"transform":0},
         "focused":false}
      ],"workspaces":{}}"#,
    )?;
    let outputs = console_compositor::read(
      Outputs,
      r#"[
        {"id":1,"name":"DP-1","width":800,"height":480,"refreshRate":60.003,
         "x":0,"y":0,"scale":1,"transform":0},
        {"id":2,"name":"DP-2","width":800,"height":480,"refreshRate":60.003,
         "x":800,"y":0,"scale":1,"transform":0}
      ]"#,
    )?;
    Ok((profile, outputs))
  }

  #[test]
  fn native_scale_restore_includes_the_automatically_positioned_neighbor()
  -> Result<(), Box<dyn std::error::Error>> {
    let (profile, mut outputs) = scale_restore_fixture()?;
    let Ok(live) = Live::from_outputs(outputs.clone());
    let changes = profile.display_rules(&live, RuleScope::Changes);
    assert!(matches!(changes.as_deref(), Ok([(1, _)])));
    let rules = profile.display_rules(&live, RuleScope::Layout)?;
    let (first, second) = match rules.as_slice() {
      [(1, first), (2, second)] => (first, second),
      _ => return Err(Box::from("expected the complete layout")),
    };

    assert_eq!(first.scale, OutputScale(2.0));
    assert_eq!(first.refresh, RefreshHertz(60.003));
    assert_eq!(second.position, (800, 0));
    assert_eq!(second.refresh, RefreshHertz(60.003));

    let primary = outputs.first_mut().ok_or("missing first display")?;
    primary.scale = first.scale;
    let Ok(restored) = Live::from_outputs(outputs);
    let unchanged = profile.display_rules(&restored, RuleScope::Layout);
    assert!(matches!(unchanged.as_deref(), Ok([])));
    Ok(())
  }

  #[test]
  fn native_changes_use_live_ids_and_confirm_each_applied_scale()
  -> Result<(), Box<dyn std::error::Error>> {
    let profile: Profile = serde_json::from_str(
      r#"{
      "screens":[
        {"display":{"make":"","model":"","serial":"","connector":"DP-1"},
         "geometry":{"mode":[1920,1080],"refresh":60,"position":[0,0],"scale":1,"transform":0},
         "focused":false},
        {"display":{"make":"","model":"","serial":"","connector":"card2:eDP-1"},
         "geometry":{"mode":[1600,2560],"refresh":144,"position":[1920,0],"scale":1.247,"transform":1},
         "focused":true}
      ],"workspaces":{}
    }"#,
    )?;
    let mut outputs = console_compositor::read(
      Outputs,
      r#"[
      {"id":37,"name":"card2:eDP-1","width":1600,"height":2560,"refreshRate":60,
       "x":2400,"y":0,"scale":1,"transform":0},
      {"id":19,"name":"DP-1","width":1920,"height":1080,"refreshRate":60.003,
       "x":240,"y":0,"scale":1,"transform":0}
    ]"#,
    )?;
    let Ok(live) = Live::from_outputs(outputs.clone());
    let changes = profile.display_rules(&live, RuleScope::Layout)?;
    let scales = configure_native(&changes, |batch| {
      let &[(external, monitor), (id, rule)] = batch else {
        return Err(Unresumed::Setup(SetupFailure::DisplaysChanged));
      };
      assert_eq!((external, monitor.connector), (19, "DP-1"));
      assert_eq!(monitor.position, (0, 0));
      assert_eq!(monitor.refresh, RefreshHertz(60.003));
      assert_eq!((id, rule.connector), (37, "card2:eDP-1"));
      assert_eq!(rule.refresh, RefreshHertz(144.0));
      assert_eq!(
        (rule.position, rule.touch),
        ((1920, 0), TouchUpdate::Rotate)
      );
      assert_eq!(rule.scale, OutputScale(1.247));
      Ok(BTreeMap::from([
        ((external, monitor.connector), monitor.scale),
        ((id, rule.connector), OutputScale(1.25)),
      ]))
    })?;
    assert!(matches!(
      profile.layout_matches(&live, &scales),
      Ok(Agreement::Different)
    ));
    let panel = outputs.first_mut().ok_or("missing panel")?;
    panel.position = (1920, 0);
    panel.transform = 1;
    panel.refresh = RefreshHertz(144.0);
    panel.scale = OutputScale(1.25);
    let external = outputs.last_mut().ok_or("missing external monitor")?;
    external.position = (0, 0);
    let Ok(current) = Live::from_outputs(outputs);
    assert!(matches!(
      profile.layout_matches(&current, &scales),
      Ok(Agreement::Same)
    ));
    Ok(())
  }

  #[test]
  fn an_unsupported_native_mirror_leaves_its_source_alone() {
    let source = OutputRule {
      connector: "eDP-1",
      mode: (1920, 1080),
      refresh: RefreshHertz(60.0),
      scale: OutputScale(1.25),
      position: (0, 0),
      transform: 0,
      mirror: None,
      touch: TouchUpdate::Preserve,
    };
    let mirror = OutputRule {
      connector: "card2:DP-1",
      mirror: Some(source.connector),
      ..source
    };
    let mut sent = Vec::new();
    let result = configure_native(&[(1, source), (2, mirror)], |batch| {
      sent.extend(batch.iter().map(|(id, _)| *id));
      Ok(BTreeMap::new())
    });
    assert!(matches!(
      result,
      Err(Unresumed::Setup(SetupFailure::ApplyingSetup(_)))
    ));
    assert_eq!(sent.len(), 0);
  }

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
