//! What was open, written down, and put back.
//!
//! Two files per session, because they answer two different questions. `exec.conf`
//! is the list of commands that start the programs again, one line each, with the
//! rules the window wants in front of it. `clients.json` is what each window was
//! like once it was there -- which workspace, where, how big, floating or pinned
//! or filling the screen -- and it is read as windows appear, because a program
//! that has just been started has no window yet to move.
//! Console and Hyprland can attach a launch tag to a window when it maps.
//! Untagged launches use the saved application identity and title.
//!
//! ## A desktop with nothing on it is not a session
//!
//! Logging out closes every window a second or two before the compositor stops,
//! and a saver watching that sees an empty desktop and writes it down. What was
//! on the screen all day is then gone, and nothing looks wrong: the file is
//! there, it is valid, it says nothing was open. So a save of nothing is refused
//! and the session already on disk stands. Throwing one away is `delete`, which
//! is a thing someone asks for.
//!
//! A window closing is the same fault a minute earlier. It is written down, but
//! only after [`LOSS_SETTLES_AFTER`], because the first thing a log-out looks
//! like is one window closing.
//!
//! ## Every relaunched window has a distinct identity
//!
//! The compositor attaches a tag to windows launched by this restore. Older
//! snapshots and windows opened by a shared process fall back to their class,
//! title and workspace.
//!
//! ## Closing a window is asked of the compositor
//!
//! The fork this came from cleared the screen by sending each window's process a
//! signal. That is one program deciding to end another one on a desktop where the
//! compositor owns windows, and it takes a whole program down when one of its
//! windows was on the screen. `hl.dsp.window.close` is the same request made to
//! the thing that can refuse it, and it is what the close button asks for.
//!
//! ## A special workspace is known by its name and not by its number
//!
//! Hyprland numbers them from -99 downwards, one further down for every one
//! that exists, so the second special workspace anyone makes is -98 and a
//! program that knows only -99 writes that number down as though it were a
//! workspace someone could ask for. `workspace -98 silent` names nothing, and
//! the window comes back wherever a rule the compositor cannot read leaves it.
//! What survives is the name -- `special:sky` is what it was called and what
//! asks for it back -- so the number decides nothing here. The two places that
//! ask spell the answer differently: a rule prefix takes the name as a word and
//! a dispatcher takes it quoted, which is why they are one question and two
//! sentences.
//!
//! ## Where a window goes back is the layout's, unless it floats
//!
//! A tiled window has no place of its own. The layout puts it where the windows
//! around it leave room, and pixels asked for over that are refused or held
//! until the next window disagrees with them. What decides where a tiled window
//! lands is the layout. For a two-pane Dwindle split its axis and ratio can
//! be inferred from the bounds. A corner and a size are asked of a window that
//! floats -- and of a floating window both are asked, because a window that
//! comes back the wrong size is the same fault as one that comes back in the
//! wrong place, and the rule prefix meant to have settled it is applied as the
//! window maps rather than after the program has decided what it wanted.
//!
//! ## A maximized window comes back sharing its place
//!
//! Nothing on this desktop maximizes any more: a window alone on a place fills
//! it because the layout gives it the whole of it, and one maximized over a
//! place it shares hides whatever else is there. Sessions written down while
//! every window was maximized still say so, and putting that back left a
//! browser covering the windows carried onto its place after it. So maximized
//! is written down as it was and put back as tiled. Filling the screen is not
//! the same request -- a film asked for it -- and it still comes back.
//!
//! ## A program with no window is not in a session
//!
//! What is written down is what the compositor can be asked about, and a
//! program that sits in the tray or waits on a socket has no window to be asked
//! about. That is not a gap here: what this device runs without a window is
//! what `desktop.conf` starts under `[services]`, and it is running again
//! before anyone has logged in. A session is the windows.
//!
//! ## `Saved` spells booleans because JSON does
//!
//! Everywhere else in this desktop what a window is doing is a name --
//! [`console_compositor::Floating`] and its siblings. `Saved` is not that; it is
//! the shape of a file, and the file is JSON, whose vocabulary for these is
//! `true` and `false`. So the names are turned into the file's words on the way
//! out and read back into names on the way in, and no caller sees a bare boolean.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;

use console_core_time::Duration;
use std::time::Instant;

use console_compositor::events::CompositorEvent;
use console_compositor::setup::DisplayLock;
use console_compositor::socket::Connection;
use console_compositor::{
  Coordinates, DispatchResult, Filling, Floating, FullscreenMode, Operation, Pinned, Window,
  WindowAction, WindowChange,
};
use console_concurrency::Cores;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{LocalFiles, Reader, Stored, Writer};
use console_core_external_programs::{LocalPrograms, Programs};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::Machine;
use console_core_time::MonotonicClock;
use console_events::subscription::{LocalSubscriptions, Received, Subscriber};
use console_program_contract::EventGroup;
use console_program_lifetime::{Children, Detached, LocalChildren, let_go};
use console_response_times::{LocalTiming, Note, TimingSources, Wait, Waiting, observation};
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};
use console_waiting::{Effect, Outcome, Ready, Schedule};

use crate::ending::{Coordination, CoordinationServices, LocalCoordination, ShutdownStatus};
use crate::starting::what_starts_it;
use crate::{LocalName, Unresumed};

mod restoration;
mod setup;
mod tiling;

use restoration::{Observed, Restoration, Targets};

const NO_SCREEN_NAMED: i64 = 0;

const EXEC_NAME: &str = "exec.conf";
const CLIENTS_NAME: &str = "clients.json";

const TICK: Duration = Duration::from_secs(1);
const WINDOW_POLL: Duration = Duration::from_millis(250);

const LOSS_SETTLES_AFTER: Duration = Duration::from_secs(15);

const CLOSING_SETTLES: Duration = Duration::from_secs(10);

const EVENTS_PER_CHECK: u32 = 256;
const WINDOW_COMMAND_WORKERS: NonZeroU32 = match NonZeroU32::new(4) {
  Some(workers) => workers,
  None => NonZeroU32::MIN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Really {
  Truly,
  Simulated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restoring {
  MovingWhatIsOpen,
  StartingItAgain,
}

#[derive(Clone, Copy)]
enum Opening {
  Login,
  Replace,
  Move,
}

enum LaunchPlan {
  Empty,
  Legacy(Vec<String>),
  Recorded,
}

enum DisplayProfiles {
  Legacy,
  Recorded(Vec<setup::Profile>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplicates {
  OnePerProgram,
  OnePerWindow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restore {
  Windows,
  NothingSaved(PathBuf),
}

pub trait DisplayServices {
  type Compositor: DisplayLock;
  type Files: FileSystem + Reader + Writer;
  type WaitingClock: Clock;
  type Children: Children;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn files(&mut self) -> &mut Self::Files;

  fn waiting_clock(&mut self) -> Result<Self::WaitingClock, Never>;

  fn children(&mut self) -> &mut Self::Children;

  fn show_notice(&mut self, command: &mut Command) -> std::io::Result<Detached>;
}

pub trait RestoreServices: DisplayServices {
  type Programs: Programs;
  type Timing: TimingSources + console_response_times::writing::Journal;

  fn programs(&mut self) -> &mut Self::Programs;

  fn timing(&mut self) -> &mut Self::Timing;

  fn process_id(&self) -> Result<u32, Never>;
}

pub trait SnapshotServices: DisplayServices {
  type Coordination: CoordinationServices;

  fn coordination(&mut self) -> &mut Self::Coordination;

  fn desktop_commands(&mut self) -> Result<HashMap<String, String>, Never>;

  fn window_commands(
    &mut self,
    windows: &[Window],
    known: &HashMap<String, String>,
  ) -> Result<Vec<Result<String, Unresumed>>, Unresumed>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn resume_jobs<Provider: WatchServices>(
  really: Really,
  restoring: Restoring,
) -> impl Effect<(), Never, Provider> {
  move |services: &mut Provider| match (really, restoring) {
    (Really::Simulated, _) | (Really::Truly, Restoring::MovingWhatIsOpen) => Ok(()),
    (Really::Truly, Restoring::StartingItAgain) => {
      match services.recover_jobs() {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("console-resume: restoring background jobs: {fault}")
        }
      }

      Ok(())
    }
  }
}

pub trait WatchServices: SnapshotServices + MonotonicClock<Instant = Instant> {
  type Subscription;

  fn recover_jobs(&mut self) -> std::io::Result<()>;

  fn subscribe(&mut self) -> Result<Self::Subscription, Never>;

  fn next(&mut self, subscription: &mut Self::Subscription) -> Result<Option<Received>, Never>;

  fn checkpoint_cpu_time(&mut self) -> Result<Option<Duration>, Never>;

  fn record_checkpoint(&mut self, checkpoint: CheckpointObservation) -> Result<(), Never>;
}

pub struct LocalWatch {
  compositor: console_compositor::LocalCompositor,
  files: LocalFiles,
  children: LocalChildren,
  programs: LocalPrograms,
  timing: LocalTiming,
  coordination: LocalCoordination,
}

impl Default for LocalWatch {
  fn default() -> Self {
    Self {
      compositor: console_compositor::LocalCompositor::default(),
      files: LocalFiles,
      children: LocalChildren,
      programs: LocalPrograms,
      timing: LocalTiming,
      coordination: LocalCoordination::default(),
    }
  }
}

impl RestoreServices for LocalWatch {
  type Programs = LocalPrograms;
  type Timing = LocalTiming;

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.programs
  }

  fn timing(&mut self) -> &mut Self::Timing {
    &mut self.timing
  }

  fn process_id(&self) -> Result<u32, Never> {
    Ok(std::process::id())
  }
}

impl SnapshotServices for LocalWatch {
  type Coordination = LocalCoordination;

  fn coordination(&mut self) -> &mut Self::Coordination {
    &mut self.coordination
  }

  fn desktop_commands(&mut self) -> Result<HashMap<String, String>, Never> {
    crate::starting::from_desktop_files()
  }

  fn window_commands(
    &mut self,
    windows: &[Window],
    known: &HashMap<String, String>,
  ) -> Result<Vec<Result<String, Unresumed>>, Unresumed> {
    let Ok(cores) = Cores::limited(WINDOW_COMMAND_WORKERS);

    console_concurrency::for_each(cores, windows, |window| what_starts_it(window, known))
      .map_err(Unresumed::WindowCommands)
  }
}

impl LocalWatch {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self::default())
  }
}

impl MonotonicClock for LocalWatch {
  type Instant = Instant;

  fn now(&self) -> Result<Instant, Never> {
    SystemMonotonicClock.now()
  }
}

impl DisplayServices for LocalWatch {
  type Compositor = console_compositor::LocalCompositor;
  type Files = LocalFiles;
  type WaitingClock = LiveClock;
  type Children = LocalChildren;

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn waiting_clock(&mut self) -> Result<Self::WaitingClock, Never> {
    LiveClock::started()
  }

  fn children(&mut self) -> &mut Self::Children {
    &mut self.children
  }

  fn show_notice(&mut self, command: &mut Command) -> std::io::Result<Detached> {
    let_go().run(command)
  }
}

impl WatchServices for LocalWatch {
  type Subscription = Subscriber;

  fn recover_jobs(&mut self) -> std::io::Result<()> {
    use console_operating_system_linux::program_runtime::background_job::BackgroundJobs;
    use console_program_contract::background_job::{Pausable, Work};

    Pausable::<Work>::Recover.run(&mut BackgroundJobs)
  }

  fn subscribe(&mut self) -> Result<Self::Subscription, Never> {
    LocalSubscriptions::run(console_events::subscription::connect(&[
      EventGroup::Compositor,
    ]))
  }

  fn next(&mut self, subscription: &mut Self::Subscription) -> Result<Option<Received>, Never> {
    let Ok(received) = subscription.received();

    Ok(match received.try_recv() {
      Ok(event) => Some(event),
      Err(std::sync::mpsc::TryRecvError::Empty | std::sync::mpsc::TryRecvError::Disconnected) => {
        None
      }
    })
  }

  fn checkpoint_cpu_time(&mut self) -> Result<Option<Duration>, Never> {
    observation::cpu_time().run(&mut self.timing)
  }

  fn record_checkpoint(&mut self, checkpoint: CheckpointObservation) -> Result<(), Never> {
    recorded_checkpoint(checkpoint, &mut self.timing)
  }
}

#[derive(Default)]
struct WatchCounts {
  checks: u64,
  events: u64,
  title_events: u64,
  output_events: u64,
  reconnects: u64,
}

struct CheckpointWatch<'a> {
  at: &'a Path,
  interval: Duration,
  recall: setup::RecallMode,
  patience: Schedule,
}

struct CheckpointCursor<Subscription> {
  saved_when: Instant,
  jobs_checked: Instant,
  watcher: setup::Watcher,
  subscriber: Subscription,
  previous: Option<u64>,
}

struct CheckpointPoll<'a, Services: WatchServices> {
  changes: Changes,
  counts: WatchCounts,
  cursor: &'a mut CheckpointCursor<Services::Subscription>,
  services: &'a mut Services,
}

impl<Services: WatchServices> CheckpointPoll<'_, Services> {
  fn check(&mut self, rule: &CheckpointWatch<'_>, really: Really) -> Result<Ready, Never> {
    self.counts.checks = self.counts.checks.saturating_add(1);

    for _ in 0..EVENTS_PER_CHECK {
      let Ok(received) = self.services.next(&mut self.cursor.subscriber);

      match received {
        Some(Received::Connected) => {
          self.counts.reconnects = self.counts.reconnects.saturating_add(1);
        }
        Some(Received::Event(change)) => {
          let Ok(()) = self.observe(&change.text);
        }
        None => break,
      }
    }

    let Ok(now) = self.services.now();
    let Ok(()) = report_setup(self.cursor.watcher.step(
      now,
      rule.at,
      really,
      rule.recall,
      self.services,
    ));
    let Ok(after_setup) = self.services.now();
    let Ok(worth) = self
      .changes
      .worth_saving(after_setup, self.cursor.saved_when, rule.interval);

    Ok(match worth {
      Worth::Saving => Ready::Yes,
      Worth::Waiting => Ready::NotYet,
    })
  }

  fn observe(&mut self, text: &str) -> Result<(), Never> {
    use console_compositor::events::OutputChange;

    self.counts.events = self.counts.events.saturating_add(1);
    let Ok(outputs) = console_compositor::events::outputs_changed(text);

    match outputs {
      OutputChange::Modified => {
        self.counts.output_events = self.counts.output_events.saturating_add(1);
        let Ok(()) = self.cursor.watcher.changed();
      }
      OutputChange::Unchanged => {}
    }

    let Ok(stirred) = console_compositor::events::read(text);
    self.counts.title_events = self.counts.title_events.saturating_add(u64::from(matches!(
      stirred,
      CompositorEvent::WindowRenamed(_)
    )));
    let Ok(observed) = self.services.now();

    note(&mut self.changes, &stirred, observed)
  }
}

#[derive(Default)]
struct WindowWrites {
  windows: u64,
  files: u64,
  signature: Option<u64>,
}

#[derive(Clone, Copy)]
enum CheckpointReason {
  Periodic,
  LayoutChanged,
  WindowClosed,
}

pub struct CheckpointObservation {
  reason: CheckpointReason,
  outcome: CheckpointOutcome,
  counts: WatchCounts,
  writes: WindowWrites,
  watch_elapsed: Duration,
  checkpoint_elapsed: Duration,
  cpu: Option<Duration>,
  content: SnapshotChange,
}

enum SnapshotChange {
  First,
  Same,
  Different,
  Unwritten,
}

impl SnapshotChange {
  fn from_signatures(previous: Option<u64>, written: Option<u64>) -> Result<Self, Never> {
    Ok(match (previous, written) {
      (_, None) => Self::Unwritten,
      (None, Some(_)) => Self::First,
      (Some(earlier), Some(current)) => match earlier.cmp(&current) {
        Ordering::Equal => Self::Same,
        Ordering::Less | Ordering::Greater => Self::Different,
      },
    })
  }
}

#[derive(Clone, Copy)]
enum CheckpointOutcome {
  Saved,
  NoWindows,
  Ending,
  Failed,
}

fn recorded_checkpoint(
  checkpoint: CheckpointObservation,
  timing: &mut (impl TimingSources + console_response_times::writing::Journal),
) -> Result<(), Never> {
  let Ok(mut waited) = Waiting::here(Wait {
    who: "console-resume",
    what: "checkpoint",
  })
  .run(timing);
  let Ok(context) = observation::here().run(timing);
  let Ok(()) = waited.observed(context);
  let Ok(()) = waited.taking("write checkpoint", checkpoint.checkpoint_elapsed);
  let reason = match checkpoint.reason {
    CheckpointReason::Periodic => "periodic",
    CheckpointReason::LayoutChanged => "layout_changed",
    CheckpointReason::WindowClosed => "window_closed",
  };
  let outcome = match checkpoint.outcome {
    CheckpointOutcome::Saved => "saved",
    CheckpointOutcome::NoWindows => "no_windows",
    CheckpointOutcome::Ending => "ending",
    CheckpointOutcome::Failed => "failed",
  };
  let Ok(()) = waited.add_note(Note {
    name: "reason",
    said: reason,
  });
  let Ok(()) = waited.add_note(Note {
    name: "outcome",
    said: outcome,
  });
  let content = match checkpoint.content {
    SnapshotChange::First => "first",
    SnapshotChange::Same => "unchanged",
    SnapshotChange::Different => "changed",
    SnapshotChange::Unwritten => "unwritten",
  };
  let Ok(()) = waited.add_note(Note {
    name: "content",
    said: content,
  });
  let Ok(watch_elapsed) = fitted::<_, u64>(checkpoint.watch_elapsed.as_micros());

  for (name, count) in [
    ("watch_checks", checkpoint.counts.checks),
    ("poll_wakeups", checkpoint.counts.checks.saturating_sub(1)),
    ("compositor_events", checkpoint.counts.events),
    ("title_events", checkpoint.counts.title_events),
    ("output_events", checkpoint.counts.output_events),
    ("reconnects", checkpoint.counts.reconnects),
    ("windows", checkpoint.writes.windows),
    ("files_written", checkpoint.writes.files),
    ("watch_elapsed_us", watch_elapsed),
  ] {
    let Ok(()) = waited.counted(name, count);
  }

  match checkpoint.cpu {
    Some(cpu) => {
      let Ok(microseconds) = fitted::<_, u64>(cpu.as_micros());
      let Ok(()) = waited.counted("process_cpu_us", microseconds);
    }
    None => {}
  }

  waited.finish().run(timing)
}

fn checkpoint(
  at: &Path,
  duplicates: Duplicates,
  services: &mut impl SnapshotServices,
  writes: &mut WindowWrites,
) -> Result<CheckpointOutcome, Unresumed> {
  let coordination = Coordination::lock().run(services.coordination())?;
  let Ok(shutdown) = match &coordination {
    Some(guard) => guard.status().run(services.coordination()),
    None => Ok(ShutdownStatus::Available),
  };

  match shutdown {
    ShutdownStatus::Ending => Ok(CheckpointOutcome::Ending),
    ShutdownStatus::Available => Sessions::write_windows(at, duplicates, services, writes),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Worth {
  Saving,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Differs {
  Yes,
  No,
}

impl From<bool> for Differs {
  fn from(different: bool) -> Self {
    match different {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placing {
  ByPixels,
  ByTheLayout,
}

pub struct Sessions {
  pub at: PathBuf,
  pub adjusting_for: Duration,
  pub really: Really,
  pub restoring: Restoring,
  pub duplicates: Duplicates,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
struct SavedText(String);

impl std::ops::Deref for SavedText {
  type Target = str;

  fn deref(&self) -> &str {
    &self.0
  }
}

impl<'de> serde::Deserialize<'de> for SavedText {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let text = <String as serde::Deserialize>::deserialize(deserializer)?;
    let Ok(length) = fitted::<_, u64>(text.len());

    match length.cmp(&u64::from(console_core_atomic_writes::MAX_TEXT_BYTES)) {
      Ordering::Less | Ordering::Equal => Ok(Self(text)),
      Ordering::Greater => Err(serde::de::Error::custom(
        "text exceeds the session file limit",
      )),
    }
  }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
  address: SavedText,
  title: SavedText,
  first_class: SavedText,
  first_title: SavedText,
  workspace: i64,
  workspace_named: SavedText,
  monitor: Option<i64>,
  floating: SavedFlag,
  pinned: SavedFlag,
  fullscreen: i64,
  at: (i64, i64),
  size: (i64, i64),
  pid: i64,
  #[serde(default)]
  command: Option<String>,
  #[serde(default)]
  focused: setup::Focus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "bool", into = "bool")]
enum SavedFlag {
  Set,
  Clear,
}

impl From<SavedFlag> for bool {
  fn from(value: SavedFlag) -> Self {
    matches!(value, SavedFlag::Set)
  }
}

impl From<bool> for SavedFlag {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Set,
      false => Self::Clear,
    }
  }
}

fn open_windows(compositor: &mut impl Connection) -> Result<Vec<Window>, Unresumed> {
  let open = console_compositor::ask(console_compositor::Clients).run(compositor)?;

  Ok(open)
}

fn to_saved(window: &Window) -> Result<Saved, Never> {
  Ok(Saved {
    address: SavedText(window.address.clone()),
    title: SavedText(window.title.clone()),
    first_class: SavedText(window.first_class.clone()),
    first_title: SavedText(window.first_title.clone()),
    workspace: window.workspace,
    workspace_named: SavedText(window.workspace_named.clone()),
    monitor: window.monitor,
    floating: SavedFlag::from(window.floating == Floating::Yes),
    pinned: SavedFlag::from(window.pinned == Pinned::Yes),
    fullscreen: match window.filling {
      Filling::None => 0,
      Filling::Maximized => 1,
      Filling::Screen => 2,
    },
    at: window.at,
    size: window.size,
    pid: window.pid,
    command: None,
    focused: setup::Focus::Unfocused,
  })
}

fn as_window(saved: &Saved) -> Result<Window, Never> {
  Ok(Window {
    address: saved.address.0.clone(),
    title: saved.title.0.clone(),
    first_class: saved.first_class.0.clone(),
    first_title: saved.first_title.0.clone(),
    workspace: saved.workspace,
    workspace_named: saved.workspace_named.0.clone(),
    monitor: saved.monitor,
    floating: match saved.floating {
      SavedFlag::Set => Floating::Yes,
      SavedFlag::Clear => Floating::No,
    },
    pinned: match saved.pinned {
      SavedFlag::Set => Pinned::Yes,
      SavedFlag::Clear => Pinned::No,
    },
    filling: match saved.fullscreen {
      1 => Filling::Maximized,
      2 => Filling::Screen,
      _filling_nothing => Filling::None,
    },
    at: saved.at,
    size: saved.size,
    pid: saved.pid,
  })
}

#[derive(Default)]
enum Changes {
  #[default]
  Unchanged,
  WindowClosed(Instant),
  SaveRequested,
}

impl Changes {
  fn checkpoint_reason(&self, waited: Outcome) -> Result<CheckpointReason, Never> {
    Ok(match (self, waited) {
      (_, Outcome::RanOut) | (Self::Unchanged, Outcome::Happened) => CheckpointReason::Periodic,
      (Self::WindowClosed(_), Outcome::Happened) => CheckpointReason::WindowClosed,
      (Self::SaveRequested, Outcome::Happened) => CheckpointReason::LayoutChanged,
    })
  }

  fn gain(&mut self) -> Result<(), Never> {
    *self = Self::SaveRequested;

    Ok(())
  }

  fn lose(&mut self, when: Instant) -> Result<(), Never> {
    match self {
      Self::Unchanged | Self::WindowClosed(_) => *self = Self::WindowClosed(when),
      Self::SaveRequested => {}
    }

    Ok(())
  }

  fn worth_saving(
    &self,
    now: Instant,
    saved: Instant,
    interval: Duration,
  ) -> Result<Worth, Never> {
    let remaining = match self {
      Self::SaveRequested => Duration::ZERO,
      Self::WindowClosed(at) => {
        LOSS_SETTLES_AFTER.saturating_sub(now.saturating_duration_since(*at))
      }
      Self::Unchanged => interval,
    };

    Ok(
      match (
        now.saturating_duration_since(saved).cmp(&interval),
        remaining,
      ) {
        (Ordering::Equal | Ordering::Greater, _) | (_, Duration::ZERO) => Worth::Saving,
        (Ordering::Less, _) => Worth::Waiting,
      },
    )
  }
}

fn note(changes: &mut Changes, stirred: &CompositorEvent, when: Instant) -> Result<(), Never> {
  match stirred {
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::WindowFilled => changes.gain(),
    CompositorEvent::WindowClosed(_) => changes.lose(when),
    CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused
    | CompositorEvent::WindowFocused
    | CompositorEvent::WindowRenamed(_)
    | CompositorEvent::ConfigurationReloaded
    | CompositorEvent::Ignored => Ok(()),
  }
}

pub(super) fn under(at: &Path, name: &str) -> Result<PathBuf, Unresumed> {
  match name.len() {
    0 => Ok(at.to_path_buf()),
    1.. => {
      let component = LocalName::read(name)?;

      Ok(at.join(component))
    }
  }
}

fn workspace_selector(saved: &Window) -> Result<String, Never> {
  console_compositor::setup::workspace_selector(saved.workspace, &saved.workspace_named)
}

fn placement(saved: &Window) -> Result<Placing, Never> {
  Ok(match (saved.floating, saved.filling) {
    (Floating::Yes, Filling::None) => Placing::ByPixels,
    (Floating::Yes, Filling::Maximized | Filling::Screen)
    | (Floating::No, Filling::None | Filling::Maximized | Filling::Screen) => {
      Placing::ByTheLayout
    }
  })
}

fn is_same_client(saved: &Window, real: &Window) -> Result<Differs, Never> {
  Ok(Differs::from(
    saved.first_class != real.first_class || saved.first_title != real.first_title,
  ))
}

fn differs<T: PartialEq>(
  real: &Window,
  saved: &Window,
  of: fn(&Window) -> T,
) -> Result<Differs, Never> {
  Ok(Differs::from(of(real) != of(saved)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dispatch<'a> {
  operation: Operation<'a>,
  about: &'a str,
}

fn asked_of_the_compositor(
  asking: Dispatch<'_>,
  window: &str,
  compositor: &mut impl Connection,
) -> Result<(), Never> {
  let Ok(done) = asking.operation.apply().run(compositor);

  match done {
    DispatchResult::Success => {}
    DispatchResult::Failure(why) => {
      console_core_logging::warn!("{window}: {about}: {why}", about = asking.about);
    }
  }

  Ok(())
}

fn restore_field<T: PartialEq>(
  real: &Window,
  saved: &Window,
  of: fn(&Window) -> T,
  really: Really,
  asking: Dispatch<'_>,
  compositor: &mut impl Connection,
) -> Result<(), Never> {
  let Ok(differs) = differs(real, saved, of);

  match differs {
    Differs::No => return Ok(()),
    Differs::Yes => {}
  }

  println!("{}: {about}", real.title, about = asking.about);

  match really {
    Really::Simulated => return Ok(()),
    Really::Truly => {}
  }

  asked_of_the_compositor(asking, &real.title, compositor)
}

fn put_back_as(saved: Filling) -> Result<Filling, Never> {
  Ok(match saved {
    Filling::Maximized | Filling::None => Filling::None,
    Filling::Screen => Filling::Screen,
  })
}

fn fill(
  real: &Window,
  saved: &Window,
  really: Really,
  compositor: &mut impl Connection,
) -> Result<(), Never> {
  let Ok(wanted) = put_back_as(saved.filling);

  match Differs::from(real.filling != wanted) {
    Differs::No => return Ok(()),
    Differs::Yes => {}
  }

  let mode = match real.filling {
    Filling::Maximized => FullscreenMode::Maximized,
    Filling::Screen | Filling::None => FullscreenMode::Fullscreen,
  };

  println!("{}: filling the screen", real.title);

  match really {
    Really::Simulated => return Ok(()),
    Really::Truly => {}
  }

  let Ok(()) = asked_of_the_compositor(
    Dispatch {
      operation: Operation::Window {
        address: &real.address,
        action: WindowAction::Focus,
      },
      about: "taking the focus first",
    },
    &real.title,
    compositor,
  );

  asked_of_the_compositor(
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::ToggleFullscreen(mode),
      },
      about: "filling the screen",
    },
    &real.title,
    compositor,
  )
}

fn adjust(
  real: &Window,
  saved: &Window,
  really: Really,
  compositor: &mut impl Connection,
) -> Result<(), Never> {
  let Ok(workspace) = workspace_selector(saved);
  let Ok(()) = restore_field(
    real,
    saved,
    |window| {
      let Ok(selector) = workspace_selector(window);

      selector
    },
    really,
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::MoveToWorkspace(&workspace),
      },
      about: "onto the workspace it was on",
    },
    compositor,
  );

  match saved.monitor {
    Some(on) => {
      let Ok(()) = restore_field(
        real,
        saved,
        |window| window.monitor,
        really,
        Dispatch {
          operation: Operation::MoveWorkspaceToMonitor {
            workspace: &workspace,
            monitor: on,
          },
          about: "onto the screen it was on",
        },
        compositor,
      );
    }
    ::core::option::Option::None => {}
  }

  let Ok(()) = restore_field(
    real,
    saved,
    |window| window.floating,
    really,
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::ToggleFloating,
      },
      about: "floating the way it was",
    },
    compositor,
  );

  let Ok(()) = restore_field(
    real,
    saved,
    |window| window.pinned,
    really,
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::TogglePinned,
      },
      about: "pinned the way it was",
    },
    compositor,
  );

  let Ok(()) = fill(real, saved, really, compositor);

  adjust_pixels(real, saved, really, compositor)
}

fn adjust_pixels(
  real: &Window,
  saved: &Window,
  really: Really,
  compositor: &mut impl Connection,
) -> Result<(), Never> {
  let Ok(placing) = placement(saved);

  match placing {
    Placing::ByTheLayout => return Ok(()),
    Placing::ByPixels => {}
  }

  let Ok(()) = restore_field(
    real,
    saved,
    |window| window.size,
    really,
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::Resize {
          x: saved.size.0,
          y: saved.size.1,
          coordinates: Coordinates::Absolute,
        },
      },
      about: "the size it was",
    },
    compositor,
  );

  restore_field(
    real,
    saved,
    |window| window.at,
    really,
    Dispatch {
      operation: Operation::ChangeWindow {
        address: &real.address,
        change: WindowChange::MoveTo(saved.at.0, saved.at.1),
      },
      about: "back where it was",
    },
    compositor,
  )
}

fn restore_windows(
  saved: &[Window],
  tags: &BTreeMap<String, String>,
  adjusting_for: Duration,
  really: Really,
  services: &mut impl RestoreServices,
) -> Result<BTreeMap<String, String>, Never> {
  match (really, saved, adjusting_for) {
    (Really::Simulated, _, _) | (_, [], _) | (_, _, Duration::ZERO) => {
      return Ok(BTreeMap::new());
    }
    (Really::Truly, [_, ..], _) => {}
  }

  let targets = Targets {
    windows: saved,
    tags,
  };
  let Ok(initial) = Restoration::initial_transition(&targets, None);
  let Ok(patience) = Schedule::asking_every(adjusting_for, WINDOW_POLL);
  let Ok(mut clock) = services.waiting_clock();
  let mut observation = (Some(initial.state), Ready::NotYet, services);

  let Ok(_settled) =
    console_waiting::until_handed(patience, &mut observation, |(state, readiness, host)| {
      match readiness {
        Ready::Yes => return Ok(Ready::Yes),
        Ready::NotYet => {}
      }

      let clients = match console_compositor::ask(console_compositor::setup::SessionClients)
        .run(host.compositor())
      {
        Ok(clients) => clients,
        Err(fault) => {
          console_core_logging::debug!(
            "console-resume: waiting to observe restored windows: {fault}"
          );
          return Ok(Ready::NotYet);
        }
      };

      let current = {
        let optional_current = state.take();

        match optional_current {
          Some(matched_current) => matched_current,
          ::core::option::Option::None => return Ok(Ready::Yes),
        }
      };

      let Ok(next) = Restoration::transition(current, Observed(clients));
      *state = Some(next.state);
      *readiness = Ready::Yes;

      for effect in next.effects {
        match effect {
          restoration::Effect::Observe => *readiness = Ready::NotYet,
          restoration::Effect::Place {
            real,
            saved: saved_2,
          } => {
            let Ok(()) = adjust(&real, saved_2, really, host.compositor());
          }
        }
      }

      Ok(*readiness)
    })
    .run(&mut clock);

  let (state, _, _) = observation;
  Ok(state.map_or_else(BTreeMap::new, |state_2| state_2.placed))
}

fn existing_windows(
  saved: &[Window],
  compositor: &mut impl Connection,
) -> Result<BTreeMap<String, String>, Unresumed> {
  let clients =
    console_compositor::ask(console_compositor::setup::SessionClients).run(compositor)?;
  let tags = BTreeMap::new();
  let targets = Targets {
    windows: saved,
    tags: &tags,
  };
  let Ok(initial) = Restoration::initial_transition(&targets, None);
  let Ok(matched) = Restoration::transition(initial.state, Observed(clients));

  Ok(matched.state.placed)
}

fn saved_windows(at: &Path, files: &mut impl Reader) -> Result<Vec<Saved>, Unresumed> {
  let at_2 = at.join(CLIENTS_NAME);

  let Ok(held) = console_core_atomic_writes::read(&at_2).run(files);

  let said = match held {
    Stored::Text(said) => said,
    Stored::Absent => return Ok(Vec::new()),
    Stored::Failed(fault) => return Err(Unresumed::Read(at_2, fault)),
  };

  serde_json::from_str(&said).map_err(|fault| Unresumed::Unparsed(at_2, fault))
}

fn what_to_start(at: &Path, files: &mut impl Reader) -> Result<Vec<String>, Unresumed> {
  let at_2 = at.join(EXEC_NAME);

  let Ok(held) = console_core_atomic_writes::read(&at_2).run(files);

  let said = match held {
    Stored::Text(said) => said,
    Stored::Absent => return Ok(Vec::new()),
    Stored::Failed(fault) => return Err(Unresumed::Read(at_2, fault)),
  };

  Ok(
    said
      .lines()
      .filter(|line| !line.trim().is_empty())
      .map(str::to_string)
      .collect(),
  )
}

fn launch_plan(
  at: &Path,
  records: &[Saved],
  files: &mut impl Reader,
) -> Result<LaunchPlan, Unresumed> {
  match records.iter().find_map(|record| record.command.as_ref()) {
    Some(_command) => return Ok(LaunchPlan::Recorded),
    None => {}
  }

  let starting = what_to_start(at, files)?;

  Ok(match starting.as_slice() {
    [] => LaunchPlan::Empty,
    [_, ..] => LaunchPlan::Legacy(starting),
  })
}

fn display_profiles(at: &Path, files: &mut impl Reader) -> Result<DisplayProfiles, Never> {
  Ok(match setup::read(at, files) {
    Ok(profiles) => match profiles.as_slice() {
      [] => DisplayProfiles::Legacy,
      [_, ..] => DisplayProfiles::Recorded(profiles),
    },
    Err(fault) => {
      let Ok(()) = report_setup(Err(fault));

      DisplayProfiles::Recorded(Vec::new())
    }
  })
}

fn start_programs(
  lines: &[String],
  really: Really,
  workspace_outputs: Option<&BTreeMap<&str, &str>>,
  services: &mut impl RestoreServices,
) -> Result<(), Never> {
  for line in lines {
    let Ok(start) = crate::lua::split_exec_line_on(line, workspace_outputs);
    let Ok(command) = crate::starting::launch_command(start.command, services.programs());

    println!("starting {command}");

    match really {
      Really::Simulated => {}
      Really::Truly => {
        let Ok(_started) = crate::lua::launching(&crate::lua::Start {
          rules: start.rules,
          command: &command,
        })
        .run(services.compositor());
      }
    }
  }

  Ok(())
}

fn report_setup(result: Result<(), Unresumed>) -> Result<(), Never> {
  match result {
    Err(fault) => {
      console_core_logging::warn!("console-resume: {fault}");
    }
    ::core::result::Result::Ok(_) => {}
  }

  Ok(())
}

fn restore_workspaces(
  profile: Option<&setup::Profile>,
  really: Really,
  services: &mut impl DisplayServices,
) -> Result<(), Never> {
  match profile {
    Some(chosen) => {
      let restored = match setup::Live::read(services) {
        Ok(current) => chosen.apply_workspaces(&current, really, services),
        Err(fault) => Err(fault),
      };

      report_setup(restored)
    }
    None => Ok(()),
  }
}

impl Sessions {
  pub fn save(&self, name: &str) -> Result<(), Unresumed> {
    LocalWatch::run(self.saving(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn saving<'snapshot, Dependency: SnapshotServices>(
    &'snapshot self,
    name: &'snapshot str,
  ) -> impl Effect<(), Unresumed, Dependency> + 'snapshot {
    move |services: &mut Dependency| {
      let at = under(&self.at, name)?;
      let _coordination = Coordination::lock().run(services.coordination())?;
      Self::save_setup(&at, services)?;
      Self::save_windows(&at, self.duplicates, services)
    }
  }

  pub(super) fn save_setup(
    at: &Path,
    services: &mut impl DisplayServices,
  ) -> Result<(), Unresumed> {
    let _editing = setup::edit(services)?;
    let live = setup::Live::read(services)?;
    setup::save(at, &live, services)
  }

  pub(super) fn save_windows(
    at: &Path,
    duplicates: Duplicates,
    services: &mut impl SnapshotServices,
  ) -> Result<(), Unresumed> {
    Self::write_windows(at, duplicates, services, &mut WindowWrites::default()).map(|_| ())
  }

  fn write_windows(
    at: &Path,
    duplicates: Duplicates,
    services: &mut impl SnapshotServices,
    writes: &mut WindowWrites,
  ) -> Result<CheckpointOutcome, Unresumed> {
    let open = open_windows(services.compositor())?;
    let Ok(windows) = fitted::<_, u64>(open.len());
    writes.windows = windows;

    match open.first() {
      Some(_something_is_open) => {}
      None => {
        println!("nothing is open, so the previously saved windows stand");

        return Ok(CheckpointOutcome::NoWindows);
      }
    }

    console_core_atomic_writes::filesystem::create_folders(at)
      .run(services.files())
      .map_err(|fault| Unresumed::Making(at.to_owned(), fault))?;

    let mut lines = String::new();

    let mut pids: BTreeSet<i64> = BTreeSet::new();
    let mut written: Vec<Saved> = Vec::new();

    let Ok(known) = services.desktop_commands();
    let commands = services.window_commands(&open, &known)?;

    let focused = match console_compositor::ask(console_compositor::ActiveWindow)
      .run(services.compositor())
    {
      Ok(window) => window.map(|window_2| window_2.address),
      Err(fault) => {
        console_core_logging::debug!("console-resume: active window unavailable: {fault}");
        None
      }
    };

    for (window, launch) in open.iter().zip(commands).rev() {
      let Ok(mut keeping) = to_saved(window);
      keeping.focused = setup::Focus::from(focused.as_deref() == Some(&window.address));

      match (duplicates, pids.get(&window.pid)) {
        (Duplicates::OnePerProgram, Some(_)) => {
          written.push(keeping);
          continue;
        }
        (Duplicates::OnePerWindow, _) | (Duplicates::OnePerProgram, None) => {}
      }

      let command = match launch {
        Ok(command) => command,
        Err(_nothing_says_what_started_it) => {
          written.push(keeping);
          continue;
        }
      };

      let _ = pids.insert(window.pid);

      let Ok(rules) = Self::rules_for(window);

      match command.split_once('\n') {
        None => {
          lines.push_str(&format!("[{rules}] {command}\n"));
        }
        Some((_first, _rest)) => {}
      }

      keeping.command = Some(command);
      written.push(keeping);
    }

    console_core_atomic_writes::whole(&at.join(EXEC_NAME), lines.as_bytes())
      .run(services.files())
      .map_err(Unresumed::Unwritten)?;
    writes.files = writes.files.saturating_add(1);

    let json =
      serde_json::to_vec(&written).map_err(|fault| Unresumed::Unparsed(at.to_owned(), fault))?;

    console_core_atomic_writes::whole(&at.join(CLIENTS_NAME), &json)
      .run(services.files())
      .map_err(Unresumed::Unwritten)?;
    writes.files = writes.files.saturating_add(1);
    let mut signature = DefaultHasher::new();
    lines.hash(&mut signature);
    json.hash(&mut signature);
    writes.signature = Some(signature.finish());

    Ok(CheckpointOutcome::Saved)
  }

  fn rules_for(window: &Window) -> Result<String, Never> {
    let Ok(selector) = workspace_selector(window);
    let workspace = format!("workspace {selector} silent");

    let floating = match window.floating {
      Floating::Yes => Some("float".to_string()),
      Floating::No => None,
    };

    let pinned = match window.pinned {
      Pinned::Yes => Some("pin".to_string()),
      Pinned::No => None,
    };

    let filling = match window.filling {
      Filling::None => 0,
      Filling::Maximized => 1,
      Filling::Screen => 2,
    };

    Ok(
      [
        Some(format!(
          "monitor {}",
          match window.monitor {
            Some(on) => on,
            None => NO_SCREEN_NAMED,
          }
        )),
        Some(workspace),
        floating,
        Some(format!("move {} {}", window.at.0, window.at.1)),
        Some(format!("size {} {}", window.size.0, window.size.1)),
        pinned,
        Some(format!("fullscreenstate {filling}")),
      ]
      .into_iter()
      .flatten()
      .collect::<Vec<String>>()
      .join(";"),
    )
  }

  pub fn clear(&self) -> Result<(), Unresumed> {
    LocalWatch::run(self.clearing())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn clearing<Dependency: DisplayServices>(&self) -> impl Effect<(), Unresumed, Dependency> {
    move |services: &mut Dependency| self.clear_with(services)
  }

  fn clear_with(&self, services: &mut impl DisplayServices) -> Result<(), Unresumed> {
    match self.really {
      Really::Simulated => return Ok(()),
      Really::Truly => {}
    }

    let open = open_windows(services.compositor())?;

    for window in open {
      let Ok(()) = asked_of_the_compositor(
        Dispatch {
          operation: Operation::Window {
            address: &window.address,
            action: WindowAction::Close,
          },
          about: "closing it",
        },
        &window.title,
        services.compositor(),
      );
    }

    let Ok(patience) = Schedule::asking_every(CLOSING_SETTLES, TICK);

    let Ok(mut clock) = services.waiting_clock();
    let Ok(waited) = console_waiting::until_handed(patience, services, |host| {
      Ok(match open_windows(host.compositor()) {
        Ok(open_2) => match open_2.first() {
          Some(_still_open) => Ready::NotYet,
          None => Ready::Yes,
        },
        Err(_the_compositor_said_nothing) => Ready::Yes,
      })
    })
    .run(&mut clock);

    match waited {
      Outcome::Happened => Ok(()),
      Outcome::RanOut => Err(Unresumed::StillOpen),
    }
  }

  fn launch_tagged(
    &self,
    records: &[Saved],
    saved: &[Window],
    workspace_outputs: Option<&BTreeMap<&str, &str>>,
    already_open: &BTreeMap<String, String>,
    services: &mut impl RestoreServices,
  ) -> Result<BTreeMap<String, String>, Never> {
    let Ok(run) = services.process_id();
    let mut tags = BTreeMap::new();

    let missing = records
      .iter()
      .zip(saved)
      .filter(|(_, target)| !already_open.contains_key(&target.address));

    for (index, (record, target)) in missing.enumerate() {
      let recorded_command = match record.command.as_deref() {
        Some(command) => command,
        None => continue,
      };
      let Ok(command) = crate::starting::launch_command(recorded_command, services.programs());
      let tag = format!("console-resume-{run}-{index}");
      let Ok(restored_rules) = Self::rules_for(target);
      let prefix = format!("[{restored_rules}]");
      let Ok(start) = crate::lua::split_exec_line_on(&prefix, workspace_outputs);
      let Ok(rules) = start.rules.with_tag(&tag);

      match self.really {
        Really::Truly => {
          let Ok(result) = crate::lua::launching(&crate::lua::Start {
            rules,
            command: &command,
          })
          .run(services.compositor());

          match result {
            DispatchResult::Failure(fault) => {
              console_core_logging::warn!(
                "console-resume: launching {}: {fault}",
                target.first_class
              );
              continue;
            }
            DispatchResult::Success => {}
          }
        }
        Really::Simulated => println!("starting {}", target.first_class),
      }

      let _previous = tags.insert(target.address.clone(), tag);
    }

    Ok(tags)
  }

  pub fn load(&self, name: &str) -> Result<Restore, Unresumed> {
    LocalWatch::run(self.loading(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn loading<'restore, Dependency: RestoreServices>(
    &'restore self,
    name: &'restore str,
  ) -> impl Effect<Restore, Unresumed, Dependency> + 'restore {
    let opening = match self.restoring {
      Restoring::StartingItAgain => Opening::Replace,
      Restoring::MovingWhatIsOpen => Opening::Move,
    };

    move |services: &mut Dependency| self.load_with(name, opening, services)
  }

  pub fn load_at_login(&self, name: &str) -> Result<Restore, Unresumed> {
    LocalWatch::run(self.loading_at_login(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn loading_at_login<'restore, Dependency: RestoreServices>(
    &'restore self,
    name: &'restore str,
  ) -> impl Effect<Restore, Unresumed, Dependency> + 'restore {
    let opening = match self.restoring {
      Restoring::StartingItAgain => Opening::Login,
      Restoring::MovingWhatIsOpen => Opening::Move,
    };

    move |services: &mut Dependency| self.load_with(name, opening, services)
  }

  fn load_with(
    &self,
    name: &str,
    opening: Opening,
    services: &mut impl RestoreServices,
  ) -> Result<Restore, Unresumed> {
    let Ok(mut waiting) = Waiting::here(Wait {
      who: "resume",
      what: "putting back",
    })
    .run(services.timing());
    let at = under(&self.at, name)?;

    let records = saved_windows(&at, services.files())?;
    let mut saved: Vec<_> = records
      .iter()
      .map(|record| {
        let Ok(window) = as_window(record);
        window
      })
      .collect();
    let plan = launch_plan(&at, &records, services.files())?;
    let Ok(layouts) = display_profiles(&at, services.files());
    let profiles = match &layouts {
      DisplayProfiles::Legacy => &[],
      DisplayProfiles::Recorded(profiles) => profiles.as_slice(),
    };
    let (editing, live) = match profiles {
      [] => (None, None),
      [_, ..] => {
        let current = match setup::edit(services) {
          Ok(lock) => setup::Live::read(services).map(|connected| (lock, connected)),
          Err(fault) => Err(fault),
        };

        match current {
          Ok((lock, connected)) => (Some(lock), Some(connected)),
          Err(fault) => {
            let Ok(()) = report_setup(Err(fault));
            (None, None)
          }
        }
      }
    };
    let profile = live.as_ref().and_then(|current| {
      let Ok(matching) = setup::matching(profiles, current);
      matching.map(|chosen| (chosen, current))
    });
    let workspace_outputs = match layouts {
      DisplayProfiles::Legacy => None,
      DisplayProfiles::Recorded(_) => {
        for window in &mut saved {
          window.monitor = None;
        }

        Some(profile.map_or_else(BTreeMap::new, |(chosen, current)| {
          let Ok(outputs) = chosen.workspace_outputs(current);
          outputs
        }))
      }
    };

    let recalled_profile = match profile {
      Some((chosen, current)) => {
        let Ok(()) = report_setup(chosen.apply_displays(current, self.really, services));

        Some(chosen)
      }
      None => None,
    };
    drop(editing);

    let Ok(()) = waiting.mark("read").run(services.timing());

    let tags = match (opening, plan) {
      (Opening::Move, _) => BTreeMap::new(),
      (Opening::Login | Opening::Replace, LaunchPlan::Empty) => {
        let Ok(()) = restore_workspaces(recalled_profile, self.really, services);
        return Ok(Restore::NothingSaved(at));
      }
      (mode @ (Opening::Login | Opening::Replace), launch) => {
        let already_open = match (mode, self.really) {
          (Opening::Replace, _) => {
            self.clear_with(services)?;
            BTreeMap::new()
          }
          (Opening::Login, Really::Truly) => existing_windows(&saved, services.compositor())?,
          (Opening::Login, Really::Simulated) | (Opening::Move, _) => BTreeMap::new(),
        };
        let Ok(()) = waiting.mark("ready").run(services.timing());
        let launched = match launch {
          LaunchPlan::Recorded => {
            let Ok(tags) = self.launch_tagged(
              &records,
              &saved,
              workspace_outputs.as_ref(),
              &already_open,
              services,
            );
            tags
          }
          LaunchPlan::Legacy(starting) => {
            let Ok(()) =
              start_programs(&starting, self.really, workspace_outputs.as_ref(), services);
            BTreeMap::new()
          }
          LaunchPlan::Empty => BTreeMap::new(),
        };
        let Ok(()) = waiting.mark("started").run(services.timing());
        let Ok(()) = waiting.finish().run(services.timing());
        launched
      }
    };

    let Ok(bound) = restore_windows(&saved, &tags, self.adjusting_for, self.really, services);

    match self.really {
      Really::Truly => {
        let Ok(()) = tiling::restore(&saved, &bound, services.compositor());
      }
      Really::Simulated => {}
    }

    let Ok(()) = restore_workspaces(recalled_profile, self.really, services);

    let focused = records
      .iter()
      .find(|record| record.focused == setup::Focus::Focused)
      .and_then(|record| bound.get(&record.address.0));

    match (self.really, focused) {
      (Really::Truly, Some(address)) => {
        let Ok(()) = asked_of_the_compositor(
          Dispatch {
            operation: Operation::Window {
              address,
              action: WindowAction::Focus,
            },
            about: "restoring focus",
          },
          "console-resume",
          services.compositor(),
        );
      }
      (Really::Simulated, _) | (Really::Truly, None) => {}
    }

    Ok(Restore::Windows)
  }

  pub fn recall(&self, name: &str) -> Result<(), Unresumed> {
    LocalWatch::run(self.recalling(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn recalling<'restore, Dependency: DisplayServices>(
    &'restore self,
    name: &'restore str,
  ) -> impl Effect<(), Unresumed, Dependency> + 'restore {
    move |services: &mut Dependency| {
      let at = under(&self.at, name)?;
      let _editing = setup::edit(services)?;
      let profiles = setup::read(&at, services.files())?;
      let live = setup::Live::read(services)?;
      let Ok(matched) = setup::matching(&profiles, &live);
      let profile = matched.ok_or(Unresumed::NoSetup(at))?;

      profile.recall(&live, self.really, services)
    }
  }

  fn watch_setups(
    &self,
    name: &str,
    interval: Duration,
    recall: setup::RecallMode,
    services: &mut impl WatchServices,
  ) -> Result<(), Unresumed> {
    let at = under(&self.at, name)?;
    let Ok(subscriber) = services.subscribe();
    let Ok(patience) = Schedule::asking_every(interval, TICK);
    let Ok(started) = services.now();
    let rule = CheckpointWatch {
      at: &at,
      interval,
      recall,
      patience,
    };
    let state = CheckpointCursor {
      saved_when: started,
      jobs_checked: started,
      watcher: setup::Watcher::default(),
      subscriber,
      previous: None,
    };
    let watched = console_core_iteration::iterate((state, services), |(mut cursor, provider)| {
      Ok(match self.watch_checkpoint(&rule, &mut cursor, provider) {
        Ok(()) => Step::Again((cursor, provider)),
        Err(fault) => Step::Halt(fault),
      })
    });

    match watched {
      Ok(fault) => Err(fault),
      Err(_endless) => Ok(()),
    }
  }

  fn watch_checkpoint<Services: WatchServices>(
    &self,
    rule: &CheckpointWatch<'_>,
    cursor: &mut CheckpointCursor<Services::Subscription>,
    services: &mut Services,
  ) -> Result<(), Unresumed> {
    let Ok(mut clock) = services.waiting_clock();
    let Ok(cpu_before) = services.checkpoint_cpu_time();
    let mut observation = CheckpointPoll {
      changes: Changes::default(),
      counts: WatchCounts::default(),
      cursor,
      services,
    };
    let Ok(waited) = console_waiting::until_handed(rule.patience, &mut observation, |poll| {
      poll.check(rule, self.really)
    })
    .run(&mut clock);
    let CheckpointPoll {
      changes,
      counts,
      cursor: observed,
      services: provider,
    } = observation;
    let Ok(reason) = changes.checkpoint_reason(waited);
    let Ok(before) = provider.now();
    let mut writes = WindowWrites::default();
    let saved = checkpoint(rule.at, self.duplicates, provider, &mut writes);
    let Ok(finished) = provider.now();
    let Ok(cpu_after) = provider.checkpoint_cpu_time();
    let cpu = cpu_before
      .zip(cpu_after)
      .map(|(earlier, later)| later.saturating_sub(earlier));
    let outcome = match &saved {
      Ok(outcome) => *outcome,
      Err(_checkpoint_error) => CheckpointOutcome::Failed,
    };
    let Ok(content) = SnapshotChange::from_signatures(observed.previous, writes.signature);
    let signature = writes.signature.or(observed.previous);
    let Ok(()) = provider.record_checkpoint(CheckpointObservation {
      reason,
      outcome,
      counts,
      writes,
      watch_elapsed: before.saturating_duration_since(observed.saved_when),
      checkpoint_elapsed: finished.saturating_duration_since(before),
      cpu,
      content,
    });
    let _outcome = saved?;
    let Ok(now) = provider.now();
    observed.saved_when = now;
    observed.previous = signature;
    let elapsed = now.saturating_duration_since(observed.jobs_checked);

    match (rule.recall, elapsed.cmp(&rule.interval)) {
      (setup::RecallMode::Recall, Ordering::Equal | Ordering::Greater) => {
        let Ok(()) = resume_jobs(self.really, self.restoring).run(provider);
        observed.jobs_checked = now;
      }
      (setup::RecallMode::Remember, _) | (setup::RecallMode::Recall, Ordering::Less) => {}
    }

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn watch<'watch, Dependency: WatchServices>(
    &'watch self,
    name: &'watch str,
    interval: Duration,
  ) -> impl Effect<(), Unresumed, Dependency> {
    move |services: &mut Dependency| {
      self.watch_setups(name, interval, setup::RecallMode::Remember, services)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn watch_and_recall<'watch, Dependency: WatchServices>(
    &'watch self,
    name: &'watch str,
    interval: Duration,
  ) -> impl Effect<(), Unresumed, Dependency> {
    move |services: &mut Dependency| {
      self.watch_setups(name, interval, setup::RecallMode::Recall, services)
    }
  }

  pub fn list(&self) -> Result<Vec<String>, Never> {
    LocalFiles::run(self.listing())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn listing<Files: FileSystem>(&self) -> impl Effect<Vec<String>, Never, Files> {
    move |files: &mut Files| self.list_with(files)
  }

  fn list_with(&self, files: &mut impl FileSystem) -> Result<Vec<String>, Never> {
    let read = match console_core_atomic_writes::filesystem::read_directory(&self.at).run(files) {
      Ok(read) => read,
      Err(_there_are_none) => return Ok(Vec::new()),
    };

    Ok(
      read
        .flatten()
        .filter(move |entry| {
          console_core_atomic_writes::filesystem::metadata(entry.path())
            .run(files)
            .is_ok_and(|metadata| metadata.is_dir())
        })
        .filter_map(|entry| match entry.file_name().into_string() {
          Ok(name) => Some(name),
          Err(_name_is_not_utf8) => None,
        })
        .collect(),
    )
  }

  pub fn delete(&self, name: &str) -> Result<(), Unresumed> {
    LocalFiles::run(self.deleting(name))
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn deleting<'session, Files: FileSystem>(
    &'session self,
    name: &'session str,
  ) -> impl Effect<(), Unresumed, Files> + 'session {
    move |files: &mut Files| {
      let at = under(&self.at, name)?;
      console_core_atomic_writes::filesystem::remove_folder_tree(&at)
        .run(files)
        .map_err(|fault| Unresumed::Removing(at, fault))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Class<'a>(&'a str);

  fn window(class: Class<'_>, title: &str) -> Result<Window, Never> {
    Ok(Window {
      address: "0x1".to_string(),
      title: title.to_string(),
      first_class: class.0.to_string(),
      first_title: title.to_string(),
      workspace: 2,
      workspace_named: "2".to_string(),
      monitor: Some(0),
      floating: Floating::No,
      pinned: Pinned::No,
      filling: Filling::None,
      at: (2, 2),
      size: (800, 600),
      pid: 42,
    })
  }

  #[test]
  fn identical_terminals_go_to_their_own_workspace_even_when_they_open_in_reverse_order() {
    use console_compositor::setup::SessionClient;

    let Ok(first) = window(Class("terminal"), "terminal");
    let second = Window {
      address: "0x2".to_owned(),
      workspace: 3,
      workspace_named: "3".to_owned(),
      ..first.clone()
    };
    let saved = [first.clone(), second.clone()];
    let tags = BTreeMap::from([
      (first.address.clone(), "console-resume-first".to_owned()),
      (second.address.clone(), "console-resume-second".to_owned()),
    ]);
    let Ok(initial) = Restoration::initial_transition(
      &Targets {
        windows: &saved,
        tags: &tags,
      },
      None,
    );
    let newer = Window {
      address: "0x3".to_owned(),
      ..first.clone()
    };
    let earlier = Window {
      address: "0x4".to_owned(),
      ..first.clone()
    };
    let Ok(restored) = Restoration::transition(
      initial.state,
      Observed(vec![
        SessionClient {
          window: newer.clone(),
          tags: vec!["console-resume-second*".to_owned()],
        },
        SessionClient {
          window: earlier.clone(),
          tags: vec!["console-resume-first*".to_owned()],
        },
      ]),
    );
    assert_eq!(
      restored.effects,
      [
        restoration::Effect::Place {
          real: newer,
          saved: &second
        },
        restoration::Effect::Place {
          real: earlier,
          saved: &first
        },
      ]
    );
  }

  fn worth(changes: &Changes) -> Result<Worth, Never> {
    let Ok(now) = SystemMonotonicClock.now();
    changes.worth_saving(now, now, Duration::from_secs(600))
  }

  fn on_special(named: &str, number: i64) -> Result<Window, Never> {
    let Ok(mut special) = window(Class("imv"), "pictures");

    special.workspace = number;
    special.workspace_named = named.to_string();

    Ok(special)
  }

  fn sessions(at: &str) -> Result<Sessions, Never> {
    Ok(Sessions {
      at: PathBuf::from(at),
      adjusting_for: Duration::from_secs(1),
      really: Really::Simulated,
      restoring: Restoring::StartingItAgain,
      duplicates: Duplicates::OnePerProgram,
    })
  }

  #[test]
  fn what_a_window_was_doing_survives_the_trip_through_the_file() {
    let Ok(mut was) = window(Class("foot"), "a shell");
    was.floating = Floating::Yes;
    was.pinned = Pinned::Yes;
    was.filling = Filling::Screen;

    let Ok(saved) = to_saved(&was);
    let Ok(again) = as_window(&saved);

    assert_eq!(again, was);
  }

  #[test]
  fn a_special_workspace_goes_by_the_name_no_number_would_carry() {
    let Ok(special) = on_special("special:sky", -99);

    assert_eq!(workspace_selector(&special), Ok("special:sky".to_string()));

    let Ok(window) = window(Class("foot"), "a shell");

    assert_eq!(workspace_selector(&window), Ok("2".to_string()));
  }

  #[test]
  fn the_second_special_workspace_is_not_the_first_one() {
    let Ok(second) = on_special("special:magic", -98);
    let Ok(rules) = Sessions::rules_for(&second);

    assert_eq!(workspace_selector(&second), Ok("special:magic".to_string()));
    assert!(rules.contains("workspace special:magic silent"), "{rules}");
    assert!(
      !rules.contains("-98"),
      "a number below -99 is a workspace no one can ask for: {rules}"
    );
  }

  #[test]
  fn a_workspace_of_someones_own_called_specials_is_not_a_special_one() {
    let Ok(mut named) = window(Class("foot"), "a shell");
    named.workspace = 4;
    named.workspace_named = "specials".to_string();

    assert_eq!(workspace_selector(&named), Ok("4".to_string()));
  }

  #[test]
  fn a_window_is_the_same_one_by_what_it_was_called_rather_than_what_it_shows() {
    let Ok(saved) = window(Class("foot"), "foot");
    let Ok(mut now) = window(Class("foot"), "foot");
    now.title = "half a build".to_string();

    assert_eq!(is_same_client(&saved, &now), Ok(Differs::No));

    let Ok(window) = window(Class("librewolf"), "foot");

    assert_eq!(is_same_client(&saved, &window), Ok(Differs::Yes));
  }

  #[test]
  fn a_special_workspace_is_asked_for_by_the_word_the_rules_take() {
    let Ok(special) = on_special("special:sky", -99);
    let Ok(rules) = Sessions::rules_for(&special);

    assert!(rules.contains("workspace special:sky silent"), "{rules}");
  }

  #[test]
  fn the_special_workspace_no_one_named_is_still_a_special_one() {
    let Ok(special) = on_special("special", -99);
    let Ok(rules) = Sessions::rules_for(&special);

    assert!(rules.contains("workspace special silent"), "{rules}");
  }

  #[test]
  fn a_tiled_window_is_left_where_the_layout_puts_it() {
    let Ok(window) = window(Class("foot"), "a shell");

    assert_eq!(placement(&window), Ok(Placing::ByTheLayout));
  }

  #[test]
  fn a_floating_window_is_put_back_by_the_corner_and_the_size_it_had() {
    let Ok(mut floats) = window(Class("imv"), "pictures");
    floats.floating = Floating::Yes;

    assert_eq!(placement(&floats), Ok(Placing::ByPixels));
  }

  #[test]
  fn a_window_filling_the_screen_is_not_shifted_about_underneath_it() {
    let Ok(mut filling) = window(Class("imv"), "pictures");
    filling.floating = Floating::Yes;
    filling.filling = Filling::Screen;

    assert_eq!(placement(&filling), Ok(Placing::ByTheLayout));
  }

  #[test]
  fn a_window_saved_maximized_comes_back_sharing_its_place_and_one_filling_the_screen_still_fills_it()
   {
    assert_eq!(put_back_as(Filling::Maximized), Ok(Filling::None));
    assert_eq!(put_back_as(Filling::Screen), Ok(Filling::Screen));
    assert_eq!(put_back_as(Filling::None), Ok(Filling::None));
  }

  #[test]
  fn a_rule_a_window_does_not_want_is_left_out_rather_than_left_empty() {
    let Ok(window) = window(Class("foot"), "a shell");
    let Ok(plain) = Sessions::rules_for(&window);

    assert!(!plain.contains("float"), "{plain}");
    assert!(
      !plain.contains(";;"),
      "an empty rule is a rule no one wrote: {plain}"
    );
  }

  #[test]
  fn a_window_that_floats_and_is_pinned_says_both() {
    let Ok(mut both) = window(Class("imv"), "pictures");
    both.floating = Floating::Yes;
    both.pinned = Pinned::Yes;

    let Ok(rules) = Sessions::rules_for(&both);

    assert!(rules.contains(";float;"), "{rules}");
    assert!(rules.contains(";pin;"), "{rules}");
  }

  #[test]
  fn a_session_with_no_name_is_the_directory_the_sessions_live_in() -> Result<(), Unresumed> {
    let at = PathBuf::from("/home/someone/.local/share/console/resume");
    let default_path = under(&at, "")?;
    let named_path = under(&at, "yesterday")?;

    assert_eq!(default_path, at);
    assert_eq!(named_path, at.join("yesterday"));

    Ok(())
  }

  #[test]
  fn a_session_name_cannot_escape_its_directory() {
    let at = Path::new("/home/someone/.local/share/console/resume");

    for invalid in ["..", "../yesterday", "/other", "a/b", "."] {
      assert!(matches!(under(at, invalid), Err(Unresumed::InvalidName(name)) if name == invalid));
    }
  }

  #[test]
  fn saved_window_text_keeps_the_existing_json_shape() -> Result<(), serde_json::Error> {
    let previous = r#"{
      "address": "0x1", "title": "notes", "first_class": "editor", "first_title": "new",
      "workspace": 2, "workspace_named": "2", "floating": false, "pinned": false,
      "fullscreen": 0, "at": [2, 2], "size": [800, 600], "pid": 42
    }"#;
    let saved: Saved = serde_json::from_str(previous)?;
    let Ok(restored) = as_window(&saved);
    let rewritten = serde_json::to_string(&saved)?;

    assert_eq!(restored.title, "notes");
    assert_eq!(restored.monitor, None);
    assert!(rewritten.contains(r#""title":"notes""#));

    let unexpected = previous.replacen('{', r#"{"unrecognized":true,"#, 1);
    let unread = serde_json::from_str::<Saved>(&unexpected);

    assert!(matches!(unread, Err(_unknown_field)));

    Ok(())
  }

  #[test]
  fn a_change_to_a_window_is_worth_saving_and_the_screen_moving_is_not() {
    let mut changes = Changes::default();
    let Ok(now) = SystemMonotonicClock.now();
    let Ok(()) = note(&mut changes, &CompositorEvent::WorkspaceChanged, now);

    assert_eq!(worth(&changes), Ok(Worth::Waiting));

    let Ok(()) = note(&mut changes, &CompositorEvent::WindowMoved, now);

    assert_eq!(worth(&changes), Ok(Worth::Saving));
  }

  #[test]
  fn repeated_window_titles_wait_for_the_regular_checkpoint()
  -> Result<(), Box<dyn std::error::Error>> {
    let mut changes = Changes::default();
    let Ok(saved) = SystemMonotonicClock.now();
    let interval = Duration::from_secs(60);
    let almost_due = saved
      .checked_add(Duration::from_secs(59))
      .ok_or("the instant before the checkpoint does not fit")?;
    let due = saved
      .checked_add(interval)
      .ok_or("the checkpoint instant does not fit")?;
    let renamed = CompositorEvent::WindowRenamed("0x1".to_string());

    let Ok(()) = note(&mut changes, &renamed, saved);
    let Ok(()) = note(&mut changes, &renamed, almost_due);

    assert_eq!(
      changes.worth_saving(almost_due, saved, interval),
      Ok(Worth::Waiting)
    );
    assert_eq!(
      changes.worth_saving(due, saved, interval),
      Ok(Worth::Saving)
    );

    Ok(())
  }

  #[test]
  fn the_checkpoint_reason_distinguishes_a_timer_from_a_layout_change() {
    let mut changes = Changes::default();
    let Ok(now) = SystemMonotonicClock.now();
    let Ok(()) = note(
      &mut changes,
      &CompositorEvent::WindowRenamed("0x1".to_owned()),
      now,
    );
    let Ok(title_churn) = changes.checkpoint_reason(Outcome::Happened);
    assert!(matches!(title_churn, CheckpointReason::Periodic));

    let Ok(()) = note(&mut changes, &CompositorEvent::WindowMoved, now);
    let Ok(moved) = changes.checkpoint_reason(Outcome::Happened);
    assert!(matches!(moved, CheckpointReason::LayoutChanged));

    let Ok(timer) = changes.checkpoint_reason(Outcome::RanOut);
    assert!(matches!(timer, CheckpointReason::Periodic));
  }

  #[test]
  fn a_window_that_has_just_closed_is_not_written_down_yet() {
    let mut changes = Changes::default();
    let Ok(now) = SystemMonotonicClock.now();
    let Ok(()) = note(
      &mut changes,
      &CompositorEvent::WindowClosed("0x1".to_string()),
      now,
    );

    assert_eq!(
      worth(&changes),
      Ok(Worth::Waiting),
      "the first thing logging out looks like is one window closing"
    );
  }

  #[test]
  fn listing_where_no_session_has_ever_been_saved_is_no_sessions_rather_than_a_fault() {
    let Ok(sessions) = sessions("/nowhere/at/all");

    assert_eq!(sessions.list(), Ok(Vec::new()));
  }
}
