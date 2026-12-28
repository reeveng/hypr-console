//! Clean desktop exits take a checkpoint before handing off to the system.
//!
//! Window capture must succeed before a requested exit. Display and music
//! captures have their own results and can leave their previous state in place.

use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{LocalFiles, Writer};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_core_external_programs::Program;
use console_core_state_machine::{EffectDependencies, Machine, Never, Queue, Service};
use console_notifications_client::{
  Application, LocalNotifications,
  saying::{Delivery, LiveNotification},
};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::wall_clock::{SystemWallClock, from_system_time};
use console_operating_system_wall_clock::{UnixTime, WallClock};
use console_program_lifetime::LocalChildren;
use console_waiting::{
  Outcome, Ready, Schedule,
  clock::{Clock, LiveClock},
  until_handed,
};

use crate::{FileFailure, ProcessFailure, WindowsFailure};
use crate::{
  Unresumed, already,
  session::{Duplicates, Really, Sessions, SnapshotServices, under},
};

const ENDING_FOR: Duration = Duration::from_secs(30);
const CAPTURE_FOR: Duration = Duration::from_secs(5);
const REAP_FOR: Duration = Duration::from_millis(250);

pub const CAPTURE_WORKER: &str = "--capture-checkpoint";
const DISPLAYS: &str = "displays";
const WINDOWS_BY_PROGRAM: &str = "windows-by-program";
const WINDOWS_BY_INSTANCE: &str = "windows-by-instance";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  Checkpoint,
  Logout,
  Reboot,
  Poweroff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
  Idle,
  Notify,
}

pub trait Services {
  type Coordination: CoordinationServices;
  type WaitingClock: Clock;
  type Task;
  type Compositor: console_compositor::socket::Connection;
  type Notifications: Delivery;

  fn coordination(&mut self) -> &mut Self::Coordination;

  fn waiting_clock(&mut self) -> Result<Self::WaitingClock, Never>;

  fn executable(&mut self) -> io::Result<PathBuf>;

  fn spawn_capture(&mut self, command: &mut Command) -> io::Result<Self::Task>;

  fn capture_status(&mut self, child: &mut Self::Task) -> io::Result<Option<ExitStatus>>;

  fn stop_capture(&mut self, child: &mut Self::Task, patience: Duration) -> io::Result<()>;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn wait_for_exit(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn notifications(&mut self) -> Self::Notifications;
}

#[derive(Default)]
pub struct LocalEnding {
  coordination: LocalCoordination,
  compositor: console_compositor::LocalCompositor,
}

impl Services for LocalEnding {
  type Coordination = LocalCoordination;
  type WaitingClock = LiveClock;
  type Task = BoundToParent;
  type Compositor = console_compositor::LocalCompositor;
  type Notifications = LocalNotifications;

  fn coordination(&mut self) -> &mut Self::Coordination {
    &mut self.coordination
  }

  fn waiting_clock(&mut self) -> Result<LiveClock, Never> {
    LiveClock::started()
  }

  fn executable(&mut self) -> io::Result<PathBuf> {
    std::env::current_exe()
  }

  fn spawn_capture(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    console_operating_system::Effect::run(alongside(), command)
  }

  fn capture_status(&mut self, child: &mut BoundToParent) -> io::Result<Option<ExitStatus>> {
    LocalChildren::run(child.try_wait())
  }

  fn stop_capture(&mut self, child: &mut BoundToParent, patience: Duration) -> io::Result<()> {
    LiveClock::run(child.kill_and_wait(patience)).map(drop)
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn wait_for_exit(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)
  }

  fn notifications(&mut self) -> LocalNotifications {
    LocalNotifications::default()
  }
}

impl Action {
  fn preparing(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Checkpoint => "Saving your session…",
      Self::Logout => "Preparing to log out…",
      Self::Reboot => "Preparing to restart…",
      Self::Poweroff => "Preparing to shut down…",
    })
  }

  fn finishing(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Checkpoint => "Session saved",
      Self::Logout => "Logging out…",
      Self::Reboot => "Restarting…",
      Self::Poweroff => "Shutting down…",
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Capture {
  Displays,
  Windows,
  Music,
}

const CAPTURES: [Capture; 3] = [Capture::Displays, Capture::Windows, Capture::Music];

#[derive(Debug, PartialEq, Eq)]
enum Effect {
  Capture(Capture),
  End(Action),
  ReportWindowFailure,
}

impl Capture {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Displays => &[Service::Compositor, Service::Display, Service::FileSystem],
      Self::Windows => &[Service::Compositor, Service::FileSystem],
      Self::Music => &[Service::MediaPlayer],
    })
  }
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Capture(capture) => return capture.services(),
      Self::End(Action::Logout) => &[Service::Compositor],
      Self::End(Action::Reboot | Action::Poweroff) => &[Service::Power],
      Self::End(Action::Checkpoint) | Self::ReportWindowFailure => &[],
    })
  }
}

struct Ending;

struct Capturing {
  action: Action,
  pending: BTreeSet<Capture>,
  windows: WindowCapture,
}

enum State {
  Capturing(Capturing),
  Finished,
}

enum WindowCapture {
  Pending,
  Saved,
  Failed,
}

#[derive(Clone, Copy)]
enum Captured {
  Saved,
  Failed,
}

struct Completion {
  which: Capture,
  result: Captured,
}

impl Machine for Ending {
  type Input = Action;
  type State = State;
  type Request = Completion;
  type Effect = Effect;

  fn initialize(
    action: &Action,
    _: Option<State>,
    effects: &mut Queue<Effect>,
  ) -> Result<State, Never> {
    let Ok(()) = effects.offer_all(CAPTURES.into_iter().map(Effect::Capture));

    Ok(State::Capturing(Capturing {
      action: *action,
      pending: BTreeSet::from(CAPTURES),
      windows: WindowCapture::Pending,
    }))
  }

  fn handle(
    state: State,
    completed: Completion,
    effects: &mut Queue<Effect>,
  ) -> Result<State, Never> {
    match state {
      State::Capturing(mut capturing) => {
        let Ok(()) = capturing.record(completed);

        match capturing.pending.len() {
          0 => capturing.finish(effects),
          1.. => Ok(State::Capturing(capturing)),
        }
      }
      State::Finished => Ok(State::Finished),
    }
  }
}

impl Capturing {
  fn record(&mut self, completed: Completion) -> Result<(), Never> {
    match self.pending.take(&completed.which) {
      Some(Capture::Windows) => {
        self.windows = match completed.result {
          Captured::Saved => WindowCapture::Saved,
          Captured::Failed => WindowCapture::Failed,
        };
      }
      Some(Capture::Displays | Capture::Music) | None => {}
    }

    Ok(())
  }

  fn finish(self, effects: &mut Queue<Effect>) -> Result<State, Never> {
    let effect = match (self.windows, self.action) {
      (WindowCapture::Saved, Action::Checkpoint) => return Ok(State::Finished),
      (WindowCapture::Saved, action) => Effect::End(action),
      (WindowCapture::Failed | WindowCapture::Pending, _) => Effect::ReportWindowFailure,
    };
    let Ok(()) = effects.offer(effect);

    Ok(State::Finished)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn capture_worker<Dependency: SnapshotServices>(
  arguments: &[OsString],
) -> impl console_core_time::Effect<(), Unresumed, Dependency> {
  move |services: &mut Dependency| capture_with(arguments, services)
}

fn capture_with(
  arguments: &[OsString],
  services: &mut impl SnapshotServices,
) -> Result<(), Unresumed> {
  match arguments {
    [part, at] => capture_part(part, Path::new(at), services),
    _ => Err(Unresumed::Windows(WindowsFailure::Ending(
      "checkpoint worker needs a capture and a path".to_owned(),
    ))),
  }
}

fn capture_part(
  part: &OsString,
  at: &Path,
  services: &mut impl SnapshotServices,
) -> Result<(), Unresumed> {
  match part.to_str() {
    Some(DISPLAYS) => Sessions::save_setup(at, services),
    Some(WINDOWS_BY_PROGRAM) => Sessions::save_windows(at, Duplicates::OnePerProgram, services),
    Some(WINDOWS_BY_INSTANCE) => Sessions::save_windows(at, Duplicates::OnePerWindow, services),
    Some(_) | None => Err(Unresumed::Windows(WindowsFailure::Ending(
      "unknown checkpoint capture".to_owned(),
    ))),
  }
}

fn music_command() -> Result<Command, Never> {
  let Ok(mut bus) = console_bus::cli::command([
    "--user",
    "--quiet",
    "--timeout=1s",
    "--auto-start=no",
    "call",
    "org.mpris.MediaPlayer2.console",
    "/org/mpris/MediaPlayer2",
    "org.console.MusicPlayer.Session",
    "Checkpoint",
  ]);
  bus.stdout(Stdio::null()).stderr(Stdio::null());

  Ok(bus)
}

impl Capture {
  fn part(self, duplicates: Duplicates) -> Result<Option<&'static str>, Never> {
    Ok(match (self, duplicates) {
      (Self::Music, _) => None,
      (Self::Displays, _) => Some(DISPLAYS),
      (Self::Windows, Duplicates::OnePerProgram) => Some(WINDOWS_BY_PROGRAM),
      (Self::Windows, Duplicates::OnePerWindow) => Some(WINDOWS_BY_INSTANCE),
    })
  }

  fn result(self, status: ExitStatus) -> Result<Captured, Never> {
    Ok(match (self, status.success().then_some(())) {
      (_, Some(())) => Captured::Saved,
      (Self::Music, None) => Captured::Failed,
      (which, None) => {
        console_core_logging::warn!(
          "console-resume: {which:?} checkpoint worker exited with {status}"
        );
        Captured::Failed
      }
    })
  }

  fn start<Dependency: Services>(
    self,
    executable: &io::Result<PathBuf>,
    at: &Path,
    duplicates: Duplicates,
    services: &mut Dependency,
  ) -> Result<Dependency::Task, Unresumed> {
    let Ok(part) = self.part(duplicates);
    let mut command = match part {
      None => {
        let Ok(command) = music_command();
        command
      }
      Some(file_part) => {
        let executable_path = executable.as_ref().map_err(|fault| {
          Unresumed::Windows(WindowsFailure::Ending(format!(
            "finding the checkpoint executable: {fault}"
          )))
        })?;
        let Ok(mut command) = console_core_external_programs::command_for(executable_path);
        command.arg(CAPTURE_WORKER).arg(file_part).arg(at);
        command
      }
    };

    command.stdin(Stdio::null());
    services.spawn_capture(&mut command).map_err(|fault| {
      Unresumed::Process(ProcessFailure::Unsaid(
        format!("{self:?} checkpoint"),
        fault,
      ))
    })
  }
}

#[derive(Clone, Copy)]
enum Probe {
  Checking,
  Failed,
}

struct Worker<Job> {
  which: Capture,
  child: Job,
  probe: Probe,
}

impl<Job> Worker<Job> {
  fn check_exit(
    &mut self,
    services: &mut impl Services<Task = Job>,
  ) -> Result<Option<Captured>, Never> {
    match self.probe {
      Probe::Checking => {}
      Probe::Failed => return Ok(None),
    }

    match services.capture_status(&mut self.child) {
      Ok(Some(status)) => self.which.result(status).map(Some),
      Ok(None) => Ok(None),
      Err(fault) => {
        let which = self.which;
        console_core_logging::warn!("console-resume: checking {which:?} checkpoint: {fault}");
        self.probe = Probe::Failed;
        Ok(None)
      }
    }
  }
}

struct Captures<Job> {
  workers: Vec<Worker<Job>>,
  completed: Vec<Completion>,
}

fn reconcile<Dependency: Services>(
  captures: &mut Captures<Dependency::Task>,
  services: &mut Dependency,
) -> Result<Ready, Never> {
  for mut worker in std::mem::take(&mut captures.workers) {
    let Ok(result) = worker.check_exit(services);

    match result {
      Some(completed) => {
        captures.completed.push(Completion {
          which: worker.which,
          result: completed,
        });
      }
      None => captures.workers.push(worker),
    }
  }

  Ok(match captures.workers.as_slice() {
    [] => Ready::Yes,
    [_, ..] => Ready::NotYet,
  })
}

fn wait_for_captures<Dependency: Services>(
  captures: &mut Captures<Dependency::Task>,
  patience: Schedule,
  services: &mut Dependency,
) -> Result<(), Unresumed> {
  let Ok(mut clock) = services.waiting_clock();
  let Ok(waited) = console_waiting::Effect::run(
    until_handed(
      patience,
      &mut (&mut *captures, &mut *services),
      |(pending, host)| reconcile(*pending, *host),
    ),
    &mut clock,
  );

  match waited {
    Outcome::Happened => return Ok(()),
    Outcome::RanOut => {}
  }

  let mut stopped = Ok(());

  for Worker {
    which,
    mut child,
    probe: _,
  } in captures.workers.drain(..)
  {
    console_core_logging::warn!("console-resume: {which:?} checkpoint exceeded its deadline");
    captures.completed.push(Completion {
      which,
      result: Captured::Failed,
    });

    match services.stop_capture(&mut child, REAP_FOR) {
      Ok(()) => {}
      Err(fault) => {
        let pending = Unresumed::Process(ProcessFailure::Unsaid(
          format!("stopping {which:?} checkpoint"),
          fault,
        ));
        console_core_logging::warn!("console-resume: {pending}");
        stopped = Err(pending);
      }
    }
  }

  stopped
}

fn start_captures<Dependency: Services>(
  effects: impl IntoIterator<Item = Effect>,
  at: &Path,
  duplicates: Duplicates,
  services: &mut Dependency,
) -> Result<Captures<Dependency::Task>, Never> {
  let executable = services.executable();
  let mut captures = Captures {
    workers: Vec::new(),
    completed: Vec::new(),
  };

  for effect in effects {
    let which = match effect {
      Effect::Capture(which) => which,
      Effect::End(_) | Effect::ReportWindowFailure => continue,
    };

    match which.start(&executable, at, duplicates, services) {
      Ok(child) => captures.workers.push(Worker {
        which,
        child,
        probe: Probe::Checking,
      }),
      Err(fault) => {
        console_core_logging::warn!("console-resume: {fault}");
        captures.completed.push(Completion {
          which,
          result: Captured::Failed,
        });
      }
    }
  }

  Ok(captures)
}

fn take_snapshots(
  sessions: &Sessions,
  name: &str,
  action: Action,
  services: &mut impl Services,
) -> Result<Vec<Effect>, Unresumed> {
  let Ok(initial) = Ending::initial_transition(&action, None);
  let at = under(&sessions.at, name)?;
  let Ok(clock) = services.waiting_clock();
  let Ok(mut captures) = start_captures(initial.effects, &at, sessions.duplicates, services);

  let Ok(elapsed) = clock.elapsed();
  let remaining = CAPTURE_FOR.within_limits_subtract(elapsed);
  let Ok(patience) = Schedule::asking_every(remaining, Duration::from_millis(10));
  wait_for_captures(&mut captures, patience, services)?;

  let mut state = initial.state;
  let mut effects = Vec::new();

  for completed in captures.completed {
    let Ok(done) = Ending::transition(state, completed);
    state = done.state;
    effects.extend(done.effects);
  }

  Ok(effects)
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<'session, Dependency: Services>(
  sessions: &'session Sessions,
  name: &'session str,
  action: Action,
  progress: Progress,
) -> impl console_core_time::Effect<(), Unresumed, Dependency> + 'session {
  move |services: &mut Dependency| run_with(sessions, name, action, progress, services)
}

fn run_with(
  sessions: &Sessions,
  name: &str,
  action: Action,
  progress: Progress,
  services: &mut impl Services,
) -> Result<(), Unresumed> {
  match sessions.really {
    Really::Simulated => {
      println!("checkpoint session {name:?} before {action:?}");
      return Ok(());
    }
    Really::Truly => {}
  }

  let Ok(coordination) = coordinate(services.coordination());
  begin_shutdown(sessions, name, (action, progress), coordination, services)
}

fn status(
  coordination: &Option<Coordination>,
  services: &mut impl Services,
) -> Result<ShutdownStatus, Never> {
  match coordination {
    Some(guard) => console_core_time::Effect::run(guard.status(), services.coordination()),
    None => Ok(ShutdownStatus::Available),
  }
}

fn coordinate(services: &mut impl CoordinationServices) -> Result<Option<Coordination>, Never> {
  Ok(
    match console_core_time::Effect::run(Coordination::lock(), services) {
      Ok(coordination) => coordination,
      Err(fault) => {
        console_core_logging::warn!("console-resume: {fault}");
        None
      }
    },
  )
}

fn begin_shutdown(
  sessions: &Sessions,
  name: &str,
  (action, progress): (Action, Progress),
  coordination: Option<Coordination>,
  services: &mut impl Services,
) -> Result<(), Unresumed> {
  let Ok(shutdown) = status(&coordination, services);

  match shutdown {
    ShutdownStatus::Ending => return Ok(()),
    ShutdownStatus::Available => {}
  }

  let mut notice = match progress {
    Progress::Idle => None,
    Progress::Notify => {
      let Ok(made) =
        LiveNotification::with_delivery(Application("Settings"), services.notifications());

      Some(made)
    }
  };
  let Ok(preparing) = action.preparing();
  let Ok(()) = announce(&mut notice, preparing);
  let effects = take_snapshots(sessions, name, action, services)?;

  complete_snapshots(effects, coordination, notice, services)
}

fn complete_snapshots<S: Services>(
  effects: Vec<Effect>,
  coordination: Option<Coordination>,
  notice: Option<LiveNotification<S::Notifications>>,
  services: &mut S,
) -> Result<(), Unresumed> {
  for effect in effects {
    match effect {
      Effect::End(action) => {
        let Ok(()) = release(coordination, services.coordination());

        return finish(action, notice, services);
      }
      Effect::ReportWindowFailure => {
        return Err(Unresumed::Windows(WindowsFailure::WindowCheckpoint));
      }
      Effect::Capture(_) => {}
    }
  }

  Ok(())
}

fn release(
  coordination: Option<Coordination>,
  services: &mut impl CoordinationServices,
) -> Result<(), Never> {
  let marked = match coordination {
    Some(guard) => console_core_time::Effect::run(guard.mark(), services),
    None => Ok(()),
  };

  match marked {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("console-resume: {fault}"),
  }

  Ok(())
}

fn finish<S: Services>(
  action: Action,
  mut notice: Option<LiveNotification<S::Notifications>>,
  services: &mut S,
) -> Result<(), Unresumed> {
  let Ok(finishing) = action.finishing();
  let Ok(()) = announce(&mut notice, finishing);

  match end(action, services) {
    Ok(()) => {
      let Ok(()) = notice.map_or(Ok(()), LiveNotification::leave_until_expiry);

      Ok(())
    }
    Err(fault) => {
      let Ok(()) =
        console_core_time::Effect::run(Coordination::clear_stamp(), services.coordination());

      Err(fault)
    }
  }
}

fn announce(
  notice: &mut Option<LiveNotification<impl Delivery>>,
  summary: &str,
) -> Result<(), Never> {
  match notice.as_mut() {
    Some(shown) => {
      console_notifications_client::saying::Effect::run(LiveNotification::update(summary), shown)
    }
    None => Ok(()),
  }
}

fn end(action: Action, services: &mut impl Services) -> Result<(), Unresumed> {
  match action {
    Action::Checkpoint => Ok(()),
    Action::Logout => logout(services),
    Action::Reboot => power("reboot", services),
    Action::Poweroff => power("poweroff", services),
  }
}

fn logout(services: &mut impl Services) -> Result<(), Unresumed> {
  match console_core_time::Effect::run(console_compositor::exit(), services.compositor()) {
    Ok(console_compositor::DispatchResult::Success) => Ok(()),
    Ok(console_compositor::DispatchResult::Failure(why)) => {
      Err(Unresumed::Windows(WindowsFailure::Ending(why)))
    }
  }
}

fn power(word: &str, services: &mut impl Services) -> Result<(), Unresumed> {
  let Ok(mut command) = Program::Systemctl.command();
  command.arg(word);
  let status = services
    .wait_for_exit(&mut command)
    .map_err(|fault| Unresumed::Process(ProcessFailure::Unsaid("systemctl".to_owned(), fault)))?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Unresumed::Windows(WindowsFailure::Ending(format!(
      "systemctl {word}: {status}"
    )))),
  }
}

pub(crate) enum ShutdownStatus {
  Ending,
  Available,
}

pub(crate) struct Coordination {
  _lock: File,
  mark: PathBuf,
}

pub trait CoordinationServices: WallClock {
  type Files: FileSystem + Writer;

  fn files(&mut self) -> &mut Self::Files;

  fn session_mark(&mut self) -> Result<Option<PathBuf>, Never>;
}

pub struct LocalCoordination(LocalFiles);

impl Default for LocalCoordination {
  fn default() -> Self {
    Self(LocalFiles)
  }
}

impl WallClock for LocalCoordination {
  fn now(&self) -> Result<UnixTime, Never> {
    SystemWallClock.now()
  }
}

impl CoordinationServices for LocalCoordination {
  type Files = LocalFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }

  fn session_mark(&mut self) -> Result<Option<PathBuf>, Never> {
    console_core_places::LocalPlaces::run(already::mark())
  }
}

impl Coordination {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn lock<Dependency: CoordinationServices>()
  -> impl console_core_time::Effect<Option<Self>, Unresumed, Dependency> {
    |services: &mut Dependency| Self::lock_with(services)
  }

  fn lock_with(services: &mut impl CoordinationServices) -> Result<Option<Self>, Unresumed> {
    let Ok(instance) = services.session_mark();

    let instance_2 = match instance {
      Some(matched_instance) => matched_instance,
      ::core::option::Option::None => return Ok(None),
    };

    Self::open_lock(&instance_2.with_extension("ending.lock"), services).map(Some)
  }

  fn open_lock(at: &Path, services: &mut impl CoordinationServices) -> Result<Self, Unresumed> {
    match at.parent() {
      Some(parent) => {
        console_core_time::Effect::run(filesystem::create_folders(parent), services.files())
          .map_err(|fault| Unresumed::File(FileFailure::Making(parent.to_owned(), fault)))?;
      }
      ::core::option::Option::None => {}
    }

    let lock = console_core_time::Effect::run(
      console_core_atomic_writes::open_lock_file(at),
      services.files(),
    )
    .map_err(|fault| {
      Unresumed::Process(ProcessFailure::Unsaid(at.display().to_string(), fault))
    })?;
    console_core_time::Effect::run(filesystem::lock(), &mut &lock).map_err(|fault| {
      Unresumed::Process(ProcessFailure::Unsaid(at.display().to_string(), fault))
    })?;

    Ok(Self {
      _lock: lock,
      mark: at.with_extension("stamp"),
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn status<Dependency: CoordinationServices>(
    &self,
  ) -> impl console_core_time::Effect<ShutdownStatus, Never, Dependency> {
    move |services: &mut Dependency| self.status_with(services)
  }

  fn status_with(
    &self,
    services: &mut impl CoordinationServices,
  ) -> Result<ShutdownStatus, Never> {
    let stamp =
      console_core_time::Effect::run(filesystem::metadata(&self.mark), services.files())
        .and_then(|metadata| metadata.modified());
    let changed = match stamp {
      Ok(time) => time,
      Err(_stamp_unavailable) => return Ok(ShutdownStatus::Available),
    };
    let Ok(changed_2) = from_system_time(changed);
    let Ok(now) = services.now();
    let Ok(age) = now.elapsed_since(changed_2);

    Ok(match age.reject(|elapsed| *elapsed >= ENDING_FOR) {
      Some(_recent) => ShutdownStatus::Ending,
      None => ShutdownStatus::Available,
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn mark<Dependency: CoordinationServices>(
    &self,
  ) -> impl console_core_time::Effect<(), Unresumed, Dependency> {
    move |services: &mut Dependency| {
      console_core_time::Effect::run(
        console_core_atomic_writes::whole(&self.mark, b""),
        services.files(),
      )
      .map_err(|fault| Unresumed::File(FileFailure::Unwritten(fault)))
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  fn clear_stamp<Dependency: CoordinationServices>()
  -> impl console_core_time::Effect<(), Never, Dependency> {
    |services: &mut Dependency| Self::clear_with(services)
  }

  fn clear_with(services: &mut impl CoordinationServices) -> Result<(), Never> {
    match console_core_time::Effect::run(Self::lock(), services) {
      Ok(Some(guard)) => return guard.delete_stamp(services),
      Ok(None) => {}
      Err(fault) => console_core_logging::debug!("reopening the shutdown lock: {fault}"),
    }

    Ok(())
  }

  fn delete_stamp(&self, services: &mut impl CoordinationServices) -> Result<(), Never> {
    match console_core_time::Effect::run(filesystem::remove_file(&self.mark), services.files()) {
      Ok(()) => {}
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          console_core_logging::debug!("clearing the shutdown stamp: {fault}");
        }
      },
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn saved(which: Capture) -> Result<Completion, Never> {
    Ok(Completion {
      which,
      result: Captured::Saved,
    })
  }

  #[test]
  fn ending_follows_the_snapshot_effect() {
    let Ok(initial) = Ending::initial_transition(&Action::Reboot, None);
    assert_eq!(initial.effects, CAPTURES.map(Effect::Capture));

    for [first, second, third] in [
      CAPTURES,
      [Capture::Music, Capture::Windows, Capture::Displays],
    ] {
      let Ok(initial_2) = Ending::initial_transition(&Action::Reboot, None);
      let Ok(first_saved) = saved(first);
      let Ok(partial) = Ending::transition(initial_2.state, first_saved);
      assert!(partial.effects.is_empty());
      let Ok(second_saved) = saved(second);
      let Ok(almost_finished) = Ending::transition(partial.state, second_saved);
      assert!(almost_finished.effects.is_empty());
      let Ok(third_saved) = saved(third);
      let Ok(finished) = Ending::transition(almost_finished.state, third_saved);
      assert_eq!(finished.effects, [Effect::End(Action::Reboot)]);
      let Ok(third_again) = saved(third);
      let Ok(repeated) = Ending::transition(finished.state, third_again);
      assert!(repeated.effects.is_empty());
    }
  }

  #[test]
  fn logout_reports_a_failed_window_capture_instead_of_exiting() {
    let Ok(initial) = Ending::initial_transition(&Action::Logout, None);
    let Ok(windows) = Ending::transition(
      initial.state,
      Completion {
        which: Capture::Windows,
        result: Captured::Failed,
      },
    );
    assert!(windows.effects.is_empty());
    let Ok(displays_saved) = saved(Capture::Displays);
    let Ok(displays) = Ending::transition(windows.state, displays_saved);
    let Ok(music_saved) = saved(Capture::Music);
    let Ok(music) = Ending::transition(displays.state, music_saved);

    assert_eq!(music.effects, [Effect::ReportWindowFailure]);
  }
}
