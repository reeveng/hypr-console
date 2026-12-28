//! Sample one focused, visible window and account for elapsed time between samples.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use console_core_places::LocalPlaces;
use console_core_time::Duration;
use console_core_time::ElapsedTime;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Instant;

use console_applications::entry::{self, DesktopEntry, Worth};
use console_compositor::socket;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{open_lock_file, whole};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system::unix_datagram::LocalDatagrams;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system::{Effect, run_shared};
use console_waiting::clock::SystemMonotonicClock;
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
  mapped: Option<bool>,
  hidden: Option<bool>,
  class: Option<String>,
  initial_class: Option<String>,
  title: Option<String>,
  monitor: Option<i64>,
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
    let mapped = property(&mut properties, "mapped")?;
    let hidden = property(&mut properties, "hidden")?;
    let class = property(&mut properties, "class")?;
    let initial_class = property(&mut properties, "initialClass")?;
    let title = property(&mut properties, "title")?;
    let monitor = property(&mut properties, "monitor")?;
    Ok(Self {
      address,
      pid,
      mapped,
      hidden,
      class,
      initial_class,
      title,
      monitor,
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
  match (reply.mapped, reply.hidden) {
    (Some(true), Some(false)) => {}
    (Some(false) | None, _) | (Some(true), Some(true) | None) => return Ok(None),
  }

  Ok(
    reply
      .initial_class
      .as_deref()
      .reject(|class| class.trim().is_empty())
      .or(reply.class.as_deref())
      .and_then(|class| {
        let class_name = class.trim();
        let title = match reply.title.as_deref() {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => "",
        };

        let excluded = [APP_ID, "habits", "console-lock-screen"]
          .iter()
          .any(|app| class_name.eq_ignore_ascii_case(app));

        match (
          class_name,
          Equality::from(excluded),
          title.strip_prefix("Habits \u{b7} Foreground activity"),
        ) {
          ("", _, _) | (_, Equality::Equal, _) | (_, _, Some(_)) => return None,
          (_, Equality::Unequal, None) => {}
        }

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
      }),
  )
}

#[must_use]
fn app_names() -> core::result::Result<BTreeMap<String, String>, console_core_never::Never> {
  let Ok(roots) = LocalPlaces::run(console_core_places::applications());
  let Ok(paths) = console_applications::LocalDesktopFiles::run(entry::files(&roots));
  let mut names = BTreeMap::new();

  for path in paths {
    let text = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&path),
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
  let mut lock = body::<Properties>("j/locked", &mut compositor)?;
  let locked = property(&mut lock, "locked")?;

  match locked {
    Some(true) => return Ok((None, "Screen locked")),
    Some(false) => {}
    None => return Err(Box::from("Hyprland did not report its lock state")),
  }

  let Ok(status) = idle.status();

  match status {
    SeatState::Idle => return Ok((None, "Idle")),
    SeatState::Active => {}
    SeatState::Unavailable => return Ok((None, "Waiting for the Wayland idle monitor")),
  }

  let window = {
    let optional_window = focused().run(&mut compositor)?;

    match optional_window {
      Some(matched_window) => matched_window,
      None => return Ok((None, "No tracked window in focus")),
    }
  };

  let outputs = body::<Vec<Properties>>("j/monitors", &mut compositor)?;
  let monitors = outputs
    .into_iter()
    .map(MonitorPower::readings)
    .collect::<Result<Vec<_>>>()?;
  let on_screen = monitors
    .iter()
    .any(|monitor| (&monitor.id, &monitor.enabled) == (&Some(window.monitor), &Some(true)));

  match DisplayPower::from(on_screen) {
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

#[must_use]
fn between(
  previous: Sample,
  current: &Sample,
  interval: u64,
) -> core::result::Result<Option<Span>, console_core_never::Never> {
  let elapsed = match current.wall.checked_sub(previous.wall) {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let monotonic = (match current.monotonic.checked_duration_since(previous.monotonic) {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  })
  .as_secs();

  let gap = elapsed.cmp(&interval.within_limits_add(5));
  let drift = elapsed.abs_diff(monotonic).cmp(&2);

  match (elapsed, gap, drift) {
    (0, _, _) | (_, Ordering::Greater, _) | (_, _, Ordering::Greater) => return Ok(None),
    (_, Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => {}
  }

  Ok(match (previous.activity, current.activity.as_ref()) {
    (Some(activity), Some(_)) => Some(Span {
      start: previous.wall,
      end: current.wall,
      activity,
    }),
    (None, _) | (_, None) => None,
  })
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
use console_core_state_machine::Machine;
use sampling::{Request, Sampling, Work};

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
      match effect {
        Work::RefreshNames => {
          let Ok(names) = app_names();
          self.names = names;
        }
        Work::Observe(wall) => {
          let result =
            observe(&self.sites, idle, &self.names, wall).map_err(|fault| fault.to_string());
          let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());
          reply = Some(Request::Observed { at, result });
        }
        Work::Warn(message) => console_core_logging::warn!("Foreground monitor: {message}"),
        Work::Retain(span) => self.history.keep(paths, span)?,
        Work::Publish(recorder) => report::publish(paths, &recorder)?,
        Work::Wait(started) => receive_before_next_sample(paths, &mut self.sites, started)?,
      }
    }

    Ok(reply)
  }
}

fn receive_before_next_sample(paths: &Paths, sites: &mut Sites, started: Instant) -> Result<()> {
  iterate(sites, |sites_2| -> core::result::Result<_, Never> {
    let interval = match LocalFiles::run(paths.interval()) {
      Ok(interval) => Duration::from_secs(interval),
      Err(fault) => return Ok(Step::Halt(Err(fault))),
    };

    let Ok(at) = SystemMonotonicClock::run(console_core_time::monotonic_time());

    match at.time_since_or_zero(started).cmp(&interval) {
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Step::Halt(Ok(()))),
      std::cmp::Ordering::Less => Ok(match sites_2.wait_for_signal().run(&mut LocalInputWait) {
        Ok(()) => Step::Again(sites_2),
        Err(fault) => Step::Halt(Err(fault)),
      }),
    }
  })?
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
    reply.hidden = Some(true);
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
