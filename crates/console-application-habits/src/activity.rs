//! Sample one focused, visible window and account for elapsed time between samples.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use console_device_applications::entry::{self, DesktopEntry, Worth};
use console_compositor::socket;
use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{open_lock_file, whole};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system::unix_datagram::LocalDatagrams;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system::{Effect, run_shared};
use console_operating_system_waiting::clock::SystemMonotonicClock;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::idle::{Idle, LocalMonitor, SeatState};
use crate::{APP_ID, DAY, Failure, Paths, PrivateDirectories, Result};
use crate::{
  browser::{LocalInputWait, Sites},
  now, private_directory, report, stored,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Activity {
  pub app: String,
  pub site: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Span {
  pub start: u64,
  pub end: u64,
  #[serde(flatten)]
  pub activity: Activity,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSpan {
  start: u64,
  end: u64,
  app: stored::Text<65_536>,
  site: Option<stored::Text<65_536>>,
}

impl From<StoredSpan> for Span {
  fn from(record: StoredSpan) -> Self {
    Self {
      start: record.start,
      end: record.end,
      activity: Activity {
        app: record.app.0,
        site: record.site.map(|site| site.0),
      },
    }
  }
}

pub struct Window {
  pub address: String,
  pub pid: Option<u32>,
  class: String,
  monitor: i64,
}

const HISTORY_DAYS: u64 = 31;
const DAY_BYTES: u32 = 16 * 1024 * 1024;

fn body<T: DeserializeOwned>(
  request: &str,
  compositor: &mut impl socket::Connection,
) -> Result<T> {
  let reply = socket::send(request).run(compositor)?;
  let body = serde_json::from_slice(&reply)?;
  Ok(body)
}

struct FocusedReply {
  address: Option<String>,
  pid: Option<i64>,
  visibility: Visibility,
  identity: Identity,
  monitor: Option<i64>,
}

struct Identity {
  class: Option<String>,
  initial_class: Option<String>,
  title: Option<String>,
}

type Properties = Map<String, Value>;

fn property<T: DeserializeOwned>(properties: &mut Properties, name: &str) -> Result<Option<T>> {
  match properties.remove(name) {
    Some(value) => serde_json::from_value(value).map_err(Box::from),
    None => Ok(None),
  }
}

impl FocusedReply {
  fn readings(mut properties: Properties) -> Result<Self> {
    let address = property(&mut properties, "address")?;
    let pid = property(&mut properties, "pid")?;
    let visibility = Visibility::read(&mut properties)?;
    let identity = Identity::read(&mut properties)?;
    let monitor = property(&mut properties, "monitor")?;
    Ok(Self {
      address,
      pid,
      visibility,
      identity,
      monitor,
    })
  }
}

enum Visibility {
  Visible,
  Hidden,
}

impl Visibility {
  fn read(properties: &mut Properties) -> Result<Self> {
    let mapped = property(properties, "mapped")?;
    let hidden = property(properties, "hidden")?;

    Ok(match (mapped, hidden) {
      (Some(true), Some(false)) => Self::Visible,
      (Some(false) | None, _) | (Some(true), Some(true) | None) => Self::Hidden,
    })
  }
}

impl Identity {
  fn read(properties: &mut Properties) -> Result<Self> {
    let class = property(properties, "class")?;
    let initial_class = property(properties, "initialClass")?;
    let title = property(properties, "title")?;
    Ok(Self {
      class,
      initial_class,
      title,
    })
  }

  fn tracked(&self) -> core::result::Result<Option<&str>, Never> {
    let name = self
      .initial_class
      .as_deref()
      .reject(|class| class.trim().is_empty())
      .or(self.class.as_deref())
      .map(str::trim);
    let excluded = [APP_ID, "habits", "console-lock-screen"];
    let title = self
      .title
      .as_deref()
      .and_then(|text| text.strip_prefix("Habits \u{b7} Foreground activity"));

    Ok(match (name, title) {
      (None | Some(""), _) | (_, Some(_)) => None,
      (Some(class), None) => {
        Some(class).reject(|value| excluded.iter().any(|app| value.eq_ignore_ascii_case(app)))
      }
    })
  }
}

struct MonitorPower {
  id: Option<i64>,
  enabled: Option<bool>,
}

impl MonitorPower {
  fn readings(mut properties: Properties) -> Result<Self> {
    let id = property(&mut properties, "id")?;
    let enabled = property(&mut properties, "dpmsStatus")?;
    Ok(Self { id, enabled })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn focused<Dependency: socket::Connection>()
-> impl Effect<Option<Window>, Failure, Dependency> {
  |compositor: &mut Dependency| {
    let answer = body::<Option<Properties>>("j/activewindow", compositor)?;

    match answer {
      Some(properties) => {
        let reply = FocusedReply::readings(properties)?;
        let Ok(focused) = window(&reply);
        Ok(focused)
      }
      None => Ok(None),
    }
  }
}

#[must_use]
fn window(
  reply: &FocusedReply,
) -> core::result::Result<Option<Window>, console_core_never::Never> {
  match reply.visibility {
    Visibility::Visible => {}
    Visibility::Hidden => return Ok(None),
  }

  let Ok(tracked) = reply.identity.tracked();
  Ok(tracked.and_then(|class_name| {
    let pid = reply
      .pid
      .and_then(|pid| u32::try_from(pid).map_or_else(|_outside_integer_range| None, Some));
    let address = reply.address.as_ref()?;
    let monitor = reply.monitor?;

    Some(Window {
      address: address.clone(),
      pid,
      class: class_name
        .chars()
        .reject(|character| character.is_control())
        .take(128)
        .collect(),
      monitor,
    })
  }))
}

#[must_use]
fn app_names() -> core::result::Result<BTreeMap<String, String>, console_core_never::Never> {
  let Ok(roots) = LocalPlaces::run(console_device_locations::applications());
  let Ok(paths) = console_device_applications::LocalDesktopFiles::run(entry::files(&roots));
  let mut names = BTreeMap::new();

  for path in paths {
    let text = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(text) => text,
      Err(_unreadable_desktop_entry) => continue,
    };

    let Ok(entry) = DesktopEntry::read(&text);
    let Ok(worth) = entry.worth();
    let Ok(name) = entry.says();

    let name_2 = {
      let optional_name = name.reject(|_| worth != Worth::Drawing);

      match optional_name {
        Some(matched_name) => matched_name,
        None => continue,
      }
    };

    let id = path.file_stem().and_then(|stem| stem.to_str());

    let Ok(()) = app_names_for_path(&mut names, entry, name_2, id);
  }

  Ok(names)
}

fn app_names_for_path(
  names: &mut BTreeMap<String, String>,
  entry: DesktopEntry<'_>,
  name_2: &str,
  id: Option<&str>,
) -> core::result::Result<(), Never> {
  for class in [
    entry.startup_wm_class,
    id,
    id.and_then(|id_2| id_2.strip_prefix("console-")),
  ]
  .into_iter()
  .flatten()
  {
    names
      .entry(class.to_lowercase())
      .or_insert_with(|| name_2.to_owned());
  }

  Ok(())
}

fn observe(
  sites: &Sites,
  idle: &Idle,
  names: &BTreeMap<String, String>,
  at: u64,
) -> Result<(Option<Activity>, &'static str)> {
  let mut compositor = console_compositor::LocalCompositor::default();
  let reason = paused(&mut compositor, idle)?;

  match reason {
    Some(status) => return Ok((None, status)),
    None => {}
  }

  let focused = focused().run(&mut compositor)?;
  observe_window(&mut compositor, focused, sites, names, at)
}

fn observe_window(
  compositor: &mut impl socket::Connection,
  focused: Option<Window>,
  sites: &Sites,
  names: &BTreeMap<String, String>,
  at: u64,
) -> Result<(Option<Activity>, &'static str)> {
  let window = match focused {
    Some(found) => found,
    None => return Ok((None, "No tracked window in focus")),
  };

  let power = display_power(compositor, &window)?;
  activity_for(power, window, sites, names, at)
}

fn paused(compositor: &mut impl socket::Connection, idle: &Idle) -> Result<Option<&'static str>> {
  let mut lock = body::<Properties>("j/locked", compositor)?;
  let locked = property(&mut lock, "locked")?;

  match locked {
    Some(true) => return Ok(Some("Screen locked")),
    Some(false) => {}
    None => return Err(Box::from("Hyprland did not report its lock state")),
  }

  seat_pause(idle)
}

fn seat_pause(idle: &Idle) -> Result<Option<&'static str>> {
  let Ok(status) = idle.status();
  Ok(match status {
    SeatState::Idle => Some("Idle"),
    SeatState::Active => None,
    SeatState::Unavailable => Some("Waiting for the Wayland idle monitor"),
  })
}

fn display_power(
  compositor: &mut impl socket::Connection,
  window: &Window,
) -> Result<DisplayPower> {
  let outputs = body::<Vec<Properties>>("j/monitors", compositor)?;
  let monitors = outputs
    .into_iter()
    .map(MonitorPower::readings)
    .collect::<Result<Vec<_>>>()?;
  let on_screen = monitors
    .iter()
    .any(|monitor| (&monitor.id, &monitor.enabled) == (&Some(window.monitor), &Some(true)));
  Ok(DisplayPower::from(on_screen))
}

fn activity_for(
  power: DisplayPower,
  window: Window,
  sites: &Sites,
  names: &BTreeMap<String, String>,
  at: u64,
) -> Result<(Option<Activity>, &'static str)> {
  match power {
    DisplayPower::On => {}
    DisplayPower::Off => return Ok((None, "Display off")),
  }

  let Ok(site) = sites.domain(&window, at);
  let app = match names.get(&window.class.to_lowercase()) {
    Some(name) => name.clone(),
    None => window.class,
  };
  Ok((Some(Activity { app, site }), "Recording"))
}

enum DisplayPower {
  On,
  Off,
}

impl From<bool> for DisplayPower {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::On,
      false => Self::Off,
    }
  }
}

struct DayFile(String);

impl AsRef<Path> for DayFile {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[must_use]
fn day_path(paths: &Paths, day: u64) -> core::result::Result<PathBuf, console_core_never::Never> {
  Ok(
    paths
      .state
      .join("days")
      .join(DayFile(format!("{day}.json"))),
  )
}

fn read_day(paths: &Paths, day: u64, files: &mut impl FileSystem) -> Result<Vec<Span>> {
  let Ok(at) = day_path(paths, day);
  let original = stored::read::<Vec<StoredSpan>, _>(&at, DAY_BYTES).run(files)?;

  Ok(match original {
    Some(spans) => spans.into_iter().map(Span::from).collect(),
    None => Vec::new(),
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_history<Dependency: FileSystem>(
  paths: &Paths,
  now: u64,
) -> impl Effect<Vec<Span>, Failure, Dependency> {
  move |files: &mut Dependency| {
    let last = now.wrapping_div(DAY);
    let mut history = Vec::new();

    for day in last.within_limits_subtract(HISTORY_DAYS)..=last {
      let spans = read_day(paths, day, files)?;
      history.extend(spans);
    }

    Ok(history)
  }
}

fn append(
  spans: &mut Vec<Span>,
  span: Span,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let previous = spans.last_mut().reject(|last| {
      let adjacent = last.end == span.start;

      (adjacent, &last.activity) != (true, &span.activity)
    });

    match previous {
      Some(last) => last.end = span.end,
      None => spans.push(span),
    }
  };

  Ok(())
}

struct History {
  days: BTreeMap<u64, Vec<Span>>,
}

impl History {
  fn load(paths: &Paths, now: u64) -> Result<Self> {
    let last = now.wrapping_div(DAY);
    let mut days = BTreeMap::new();

    for day in last.within_limits_subtract(HISTORY_DAYS)..=last {
      let spans = read_day(paths, day, &mut LocalFiles)?;

      match spans.as_slice() {
        [_, ..] => {
          days.insert(day, spans);
        }
        [] => {}
      }
    }

    Ok(Self { days })
  }

  fn keep(&mut self, paths: &Paths, span: Span) -> Result<()> {
    let days = bool::then(span.start < span.end, || {
      span.start.wrapping_div(DAY)..=span.end.within_limits_subtract(1).wrapping_div(DAY)
    });

    for day in days.into_iter().flatten() {
      let start = span.start.max(day.within_limits_multiply(DAY));
      let end = span
        .end
        .min(day.within_limits_add(1).within_limits_multiply(DAY));
      let values = self.days.entry(day).or_default();
      let Ok(from) = Self::keep_for_day(start, values);

      match ::core::cmp::PartialOrd::partial_cmp(&(from), &(end)) {
        Some(::core::cmp::Ordering::Less) => {
          let Ok(()) = append(
            values,
            Span {
              start: from,
              end,
              activity: span.activity.clone(),
            },
          );
          let data = serde_json::to_vec(values)?;
          LocalFiles::run(whole(
            &({
              let Ok(explicit_value) = day_path(paths, day);
              explicit_value
            }),
            &data,
          ))?;
        }
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
      }
    }

    let earliest = span.end.wrapping_div(DAY);
    self
      .days
      .retain(|day, _| *day >= earliest.within_limits_subtract(HISTORY_DAYS));
    Ok(())
  }

  fn keep_for_day(start: u64, values: &mut Vec<Span>) -> core::result::Result<u64, Never> {
    Ok(match values.last() {
      Some(last) => start.max(last.end),
      None => start,
    })
  }
}

#[derive(Clone)]
struct Sample {
  wall: u64,
  monotonic: Instant,
  activity: Option<Activity>,
}

fn elapsed_times(
  previous: &Sample,
  current: &Sample,
) -> core::result::Result<Option<(u64, u64)>, Never> {
  let wall = current.wall.checked_sub(previous.wall);
  let clock = current.monotonic.checked_duration_since(previous.monotonic);
  Ok(wall.zip(clock.map(|duration| duration.as_secs())))
}

#[must_use]
fn between(
  previous: Sample,
  current: &Sample,
  interval: u64,
) -> core::result::Result<Option<Span>, console_core_never::Never> {
  let Ok(timing) = elapsed_times(&previous, current);
  let (elapsed, monotonic) = match timing {
    Some(pair) => pair,
    None => return Ok(None),
  };
  let gap = elapsed.cmp(&interval.within_limits_add(5));
  let drift = elapsed.abs_diff(monotonic).cmp(&2);

  match (elapsed, gap, drift) {
    (0, _, _) | (_, Ordering::Greater, _) | (_, _, Ordering::Greater) => return Ok(None),
    (_, Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => {}
  }

  Ok(
    previous
      .activity
      .zip(current.activity.as_ref())
      .map(|(activity, _)| Span {
        start: previous.wall,
        end: current.wall,
        activity,
      }),
  )
}

pub trait RecorderServices: PrivateDirectories {
  fn claim(&mut self, path: &Path) -> Result<Option<File>>;

  fn monitor(&mut self, record: impl FnOnce(&Idle) -> Result<()>) -> Result<()>;
}

pub struct LocalRecorder;

impl PrivateDirectories for LocalRecorder {
  fn create_private(&mut self, path: &Path) -> std::io::Result<()> {
    LocalFiles::run(filesystem::create_private_folders(path))
  }
}

impl RecorderServices for LocalRecorder {
  fn claim(&mut self, path: &Path) -> Result<Option<File>> {
    let lock = LocalFiles::run(open_lock_file(path))?;

    match filesystem::try_lock().run(&mut &lock) {
      Ok(()) => Ok(Some(lock)),
      Err(TryLockError::WouldBlock) => Ok(None),
      Err(TryLockError::Error(fault)) => Err(Box::new(fault)),
    }
  }

  fn monitor(&mut self, record: impl FnOnce(&Idle) -> Result<()>) -> Result<()> {
    crate::idle::with_monitor(record).run(&mut LocalMonitor)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn record<Dependency: RecorderServices>(
  paths: &Paths,
) -> impl Effect<(), Failure, Dependency> {
  move |services: &mut Dependency| {
    private_directory(&paths.runtime).run(services)?;
    private_directory(&paths.state.join("days")).run(services)?;
    let claimed = services.claim(&paths.runtime.join("recorder.lock"))?;
    let _lock = match claimed {
      Some(lock) => lock,
      None => return Ok(()),
    };
    services.monitor(|idle| record_samples(paths, idle))
  }
}

#[doc = "Uses no services."]
mod sampling;
use console_core_state_machine::MultiEffectMachine;
use sampling::{Capture, Operation, Report, Request, Sampling};

struct Recording {
  sites: Sites,
  names: BTreeMap<String, String>,
  history: History,
  sampling: Sampling,
}

fn record_samples(paths: &Paths, idle: &Idle) -> Result<()> {
  let sites = Sites::bind(paths).run(&mut (LocalFiles, LocalDatagrams))?;
  let Ok(names) = app_names();
  let Ok(wall) = run_shared(now(), &SystemWallClock);
  let history = History::load(paths, wall)?;
  let Ok(initial) = Sampling::initial_transition(&wall, None);
  let recording = Recording {
    sites,
    names,
    history,
    sampling: initial.state,
  };

  iterate(recording, |mut recording_2| {
    Ok(match recording_2.tick(paths, idle) {
      Ok(()) => Step::Again(recording_2),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

impl Recording {
  fn tick(&mut self, paths: &Paths, idle: &Idle) -> Result<()> {
    let interval = LocalFiles::run(paths.interval())?;
    let Ok(wall) = run_shared(now(), &SystemWallClock);
    let tick = Request::Tick { wall, interval };

    iterate(
      (self, tick),
      |(recording, request)| -> core::result::Result<_, Never> {
        Ok(match recording.drive(paths, idle, request) {
          Ok(Some(reply)) => Step::Again((recording, reply)),
          Ok(None) => Step::Halt(Ok(())),
          Err(fault) => Step::Halt(Err(fault)),
        })
      },
    )?
  }

  fn drive(&mut self, paths: &Paths, idle: &Idle, request: Request) -> Result<Option<Request>> {
    let Ok(turn) = Sampling::transition(std::mem::take(&mut self.sampling), request);
    self.sampling = turn.state;
    let mut reply = None;

    for effect in turn.effects {
      match Operation::from(effect) {
        Operation::Capture(action) => {
          let observed = self.capture(paths, idle, action)?;
          reply = observed.or(reply);
        }
        Operation::Report(record) => self.report(paths, record)?,
      }
    }

    Ok(reply)
  }

  fn report(&mut self, paths: &Paths, record: Report) -> Result<()> {
    match record {
      Report::Warn(message) => {
        console_core_logging::warn!("Foreground monitor: {message}");
        Ok(())
      }
      Report::Retain(span) => self.history.keep(paths, span),
      Report::Publish(recorder) => report::publish(paths, &recorder),
    }
  }

  fn capture(&mut self, paths: &Paths, idle: &Idle, action: Capture) -> Result<Option<Request>> {
    match action {
      Capture::RefreshNames => {
        let Ok(names) = app_names();
        self.names = names;
      }
      Capture::Observe(wall) => {
        let result =
          observe(&self.sites, idle, &self.names, wall).map_err(|fault| fault.to_string());
        let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
        return Ok(Some(Request::Observed { at, result }));
      }
      Capture::Wait(started) => receive_before_next_sample(paths, &mut self.sites, started)?,
    }

    Ok(None)
  }
}

fn receive_before_next_sample(paths: &Paths, sites: &mut Sites, started: Instant) -> Result<()> {
  iterate(sites, |sites_2| -> core::result::Result<_, Never> {
    Ok(match wait_for_sample(paths, sites_2, started) {
      Ok(Step::Again(())) => Step::Again(sites_2),
      Ok(Step::Halt(())) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn wait_for_sample(paths: &Paths, sites: &mut Sites, started: Instant) -> Result<Step<(), ()>> {
  let seconds = LocalFiles::run(paths.interval())?;
  let interval = Duration::from_secs(seconds);
  let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());

  match at.time_since_or_zero(started).cmp(&interval) {
    Ordering::Equal | Ordering::Greater => Ok(Step::Halt(())),
    Ordering::Less => {
      sites.wait_for_signal().run(&mut LocalInputWait)?;
      Ok(Step::Again(()))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_switch_counts_the_previous_sample_and_sleep_leaves_a_gap() -> Result<()> {
    let a = Activity {
      app: String::from("Editor"),
      site: None,
    };
    let b = Activity {
      app: String::from("Browser"),
      site: Some(String::from("example.org")),
    };
    let Ok(instant) = console_operating_system::unix_stream::SystemMonotonicClock::run(
      console_core_time::monotonic_time(),
    );
    let before = Sample {
      wall: 100,
      monotonic: instant,
      activity: Some(a.clone()),
    };
    let next = instant
      .checked_add(Duration::from_secs(60))
      .ok_or("test clock overflow")?;
    let after = Sample {
      wall: 160,
      monotonic: next,
      activity: Some(b),
    };
    assert_eq!(
      ({
        let Ok(explicit_value) = between(before.clone(), &after, 60);
        explicit_value
      }),
      Some(Span {
        start: 100,
        end: 160,
        activity: a
      })
    );
    let asleep = Sample {
      wall: 165,
      ..after.clone()
    };
    assert!(
      ({
        let Ok(explicit_value) = between(before.clone(), &asleep, 60);
        explicit_value
      })
      .is_none()
    );
    let idle = Sample {
      activity: None,
      ..after
    };
    assert!(
      ({
        let Ok(explicit_value) = between(before, &idle, 60);
        explicit_value
      })
      .is_none()
    );
    Ok(())
  }

  #[test]
  fn hidden_windows_are_not_observed_and_titles_are_not_needed() -> Result<()> {
    let properties = serde_json::from_str::<Properties>(
      r#"{
      "mapped": true, "hidden": false, "class": "foot", "pid": 10,
      "monitor": 0, "address": "0x34", "title": "terminal document title", "floating": false
    }"#,
    )?;
    let mut reply = FocusedReply::readings(properties)?;
    let Ok(found) = window(&reply);
    let observed = found.ok_or("visible window is missing")?;
    assert_eq!(observed.class, "foot");
    reply.visibility = Visibility::Hidden;
    let Ok(hidden) = window(&reply);
    assert!(hidden.is_none());
    Ok(())
  }

  #[test]
  fn history_preserves_the_flat_record_and_checks_its_fields() -> Result<()> {
    let original = r#"{"start":100,"end":160,"app":"Browser","site":"example.org"}"#;
    let stored = serde_json::from_str::<StoredSpan>(original)?;
    let span = Span::from(stored);
    let encoded = serde_json::to_string(&span)?;
    assert_eq!(encoded, original);
    let unexpected = serde_json::from_str::<StoredSpan>(
      r#"{"start":100,"end":160,"app":"Browser","site":null,"extra":1}"#,
    );

    match unexpected {
      Ok(_) => Err(Box::from("the history reader accepted an unknown field")),
      Err(fault) => {
        assert!(fault.is_data());
        Ok(())
      }
    }
  }
}
