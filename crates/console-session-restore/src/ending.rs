//! Clean desktop exits take a checkpoint before handing off to the system.
//!
//! Registered programs protect their own data while display and music capture
//! run. Only then can window capture read the launch arguments they published.
//! A missing or failed reply preserves the previous window snapshot and
//! requires explicit confirmation before exiting. An explicit checkpoint also
//! requires the display worker to publish the OS settings used for export.

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{LocalFiles, Writer};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{
  CONFIRM_DOES, InternalProgram, InternalPrograms, LocalInternalPrograms,
};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service, Transition,
};
use console_notifications_client::{
  Application, LocalNotifications,
  saying::{Delivery, LiveNotification},
};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};
use console_operating_system::recovery::{self, Reason};
use console_operating_system::wall_clock::{SystemWallClock, from_system_time};
use console_operating_system_wall_clock::{UnixTime, WallClock};
use console_program_lifetime::LocalChildren;
use console_operating_system_waiting::{
  Outcome, Ready, Schedule,
  clock::{Clock, LiveClock},
  until_handed,
};

use crate::{FileFailure, ProcessFailure, SetupFailure, WindowsFailure};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum Action {
  #[words(preparing = "Saving your session…", finishing = "Session saved")]
  Checkpoint,
  #[words(preparing = "Preparing to log out…", finishing = "Logging out…")]
  Logout,
  #[words(preparing = "Preparing to restart…", finishing = "Restarting…")]
  Reboot,
  #[words(preparing = "Preparing to shut down…", finishing = "Shutting down…")]
  Poweroff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
  Idle,
  Notify,
}

pub trait Checkpoints {
  fn prepare_programs(&mut self, reason: Reason, budget: Duration) -> io::Result<()>;
}

pub trait Services: Checkpoints {
  type Coordination: CoordinationServices;
  type WaitingClock: Clock;
  type Task;
  type Compositor: console_compositor::socket::Connection;
  type Notifications: Delivery;

  fn coordination(&mut self) -> &mut Self::Coordination;

  fn waiting_clock(&mut self) -> Result<Self::WaitingClock, Never>;

  fn confirm_exit(&mut self, verb: &str) -> io::Result<ExitStatus>;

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

impl Checkpoints for LocalEnding {
  fn prepare_programs(&mut self, reason: Reason, budget: Duration) -> io::Result<()> {
    let prepared = recovery::prepare(reason, budget)?;

    prepared.require_current()
  }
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

  fn confirm_exit(&mut self, verb: &str) -> io::Result<ExitStatus> {
    let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Confirm.command());
    command
      .env(CONFIRM_DOES, verb)
      .arg("Some unsaved work could not be protected. Continue and risk losing it?")
      .stdin(Stdio::null());
    let budget = CaptureBudget {
      time: Duration::from_secs(30),
      stdout_bytes: 4096,
      stderr_bytes: 4096,
    };
    console_operating_system::Effect::run(capture_command(budget), &mut command)
      .map(|output| output.status)
  }

  fn executable(&mut self) -> io::Result<PathBuf> {
    LocalInternalPrograms.current_executable()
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
  fn reason(self) -> Result<Reason, Never> {
    Ok(match self {
      Self::Checkpoint => Reason::Checkpoint,
      Self::Logout => Reason::Logout,
      Self::Reboot => Reason::Reboot,
      Self::Poweroff => Reason::Poweroff,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Capture {
  Displays,
  Windows,
  Music,
  Programs,
}

const INITIAL_CAPTURES: [Capture; 3] = [Capture::Displays, Capture::Music, Capture::Programs];

#[derive(Debug, PartialEq, Eq)]
enum Effect {
  Capture(Capture),
  End(Action),
  AtRisk(Action),
  ReportWindowFailure,
  ReportSetupFailure,
}

impl Capture {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Displays => &[Service::Compositor, Service::Display, Service::FileSystem],
      Self::Windows => &[Service::Compositor, Service::FileSystem],
      Self::Music => &[Service::MediaPlayer],
      Self::Programs => &[Service::Session, Service::Clock, Service::Channels],
    })
  }
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Capture(capture) => return capture.services(),
      Self::End(Action::Logout) => &[Service::Compositor],
      Self::End(Action::Reboot | Action::Poweroff) => &[Service::Power],
      Self::AtRisk(_) => &[Service::Panels, Service::Process],
      Self::End(Action::Checkpoint) | Self::ReportWindowFailure | Self::ReportSetupFailure => &[],
    })
  }
}

struct Ending;

struct Capturing {
  action: Action,
  pending: BTreeSet<Capture>,
  windows: WindowCapture,
  settings: Captured,
}

enum State {
  Capturing(Capturing),
  Finished,
}

enum WindowCapture {
  AwaitingPrograms,
  AtRisk,
  Pending,
  Saved,
  Failed,
}

#[derive(Clone, Copy)]
enum Captured {
  Saved,
  Failed,
}

impl From<Captured> for WindowCapture {
  fn from(result: Captured) -> Self {
    match result {
      Captured::Saved => Self::Saved,
      Captured::Failed => Self::Failed,
    }
  }
}

struct Completion {
  which: Capture,
  result: Captured,
}

#[doc = "Owner = the session ending job owns its pending captures"]
#[doc = "Lifetime = 1 turn per capture result"]
#[doc = "Cost = 1 capture per requested component"]
#[doc = "Failure = require OS settings for explicit checkpoints and windows for every action"]
#[doc = "Recovery = retry with a fresh capture set"]
#[doc = "Late events = account only for captures still outstanding"]
#[doc = "Authorize Initialize by session owner -> Capture"]
#[doc = "Authorize Completion by capture driver -> Capture, End, ReportWindowFailure, ReportSetupFailure, AtRisk"]
impl MultiEffectMachine for Ending {
  type Input = Action;
  type State = State;
  type Request = Completion;
  type Effect = Effect;

  fn initialize(
    action: &Action,
    _: Option<State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let Ok(()) = effects.offer_all(INITIAL_CAPTURES.into_iter().map(Effect::Capture));

    Ok(State::Capturing(Capturing {
      action: *action,
      pending: BTreeSet::from(INITIAL_CAPTURES),
      windows: WindowCapture::AwaitingPrograms,
      settings: Captured::Failed,
    }))
  }

  fn handle(
    state: State,
    completed: Completion,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    match state {
      State::Capturing(mut capturing) => {
        let Ok(()) = capturing.record(completed, effects);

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
  fn record(
    &mut self,
    completed: Completion,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match self.pending.take(&completed.which) {
      Some(Capture::Windows) => self.windows = WindowCapture::from(completed.result),
      Some(Capture::Programs) => match completed.result {
        Captured::Saved => {
          self.windows = WindowCapture::Pending;
          self.pending.insert(Capture::Windows);
          let Ok(()) = effects.offer(Effect::Capture(Capture::Windows));
        }
        Captured::Failed => self.windows = WindowCapture::AtRisk,
      },
      Some(Capture::Displays) => self.settings = completed.result,
      Some(Capture::Music) | None => {}
    }

    Ok(())
  }

  fn finish(self, effects: &mut impl EffectCollector<Effect>) -> Result<State, Never> {
    let effect = match (self.windows, self.action) {
      (WindowCapture::Failed | WindowCapture::Pending | WindowCapture::AwaitingPrograms, _) => {
        Effect::ReportWindowFailure
      }
      (WindowCapture::AtRisk, action) => Effect::AtRisk(action),
      (WindowCapture::Saved, Action::Checkpoint) => match self.settings {
        Captured::Failed => Effect::ReportSetupFailure,
        Captured::Saved => return Ok(State::Finished),
      },
      (WindowCapture::Saved, action) => Effect::End(action),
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
  let Ok(mut bus) = console_bus_freedesktop::cli::command([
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
  fn part(self, duplicates: Duplicates) -> Result<Option<&'static str>, Unresumed> {
    Ok(match (self, duplicates) {
      (Self::Music, _) => None,
      (Self::Programs, _) => {
        return Err(Unresumed::Windows(WindowsFailure::Ending(
          "program checkpoints require a session coordinator".to_owned(),
        )));
      }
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
    target: &CaptureTarget<'_>,
    services: &mut Dependency,
  ) -> Result<Dependency::Task, Unresumed> {
    let part = self.part(target.duplicates)?;
    let mut command = match part {
      None => {
        let Ok(command) = music_command();
        command
      }
      Some(file_part) => {
        let executable_path = target.executable.as_ref().map_err(|fault| {
          Unresumed::Windows(WindowsFailure::Ending(format!(
            "finding the checkpoint executable: {fault}"
          )))
        })?;
        let Ok(mut command) = console_device_external_programs::command_for(executable_path);
        command.arg(CAPTURE_WORKER).arg(file_part).arg(target.at);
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
  let Ok(waited) = console_operating_system_waiting::Effect::run(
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

struct CaptureTarget<'a> {
  executable: io::Result<PathBuf>,
  at: &'a Path,
  duplicates: Duplicates,
}

impl<Job> Captures<Job> {
  fn launch_effect(
    &mut self,
    effect: Effect,
    target: &CaptureTarget<'_>,
    clock: &impl Clock,
    services: &mut impl Services<Task = Job>,
  ) -> Result<(), Never> {
    match effect {
      Effect::Capture(which) => self.launch(which, target, clock, services),
      Effect::End(_)
      | Effect::AtRisk(_)
      | Effect::ReportWindowFailure
      | Effect::ReportSetupFailure => Ok(()),
    }
  }

  fn launch(
    &mut self,
    which: Capture,
    target: &CaptureTarget<'_>,
    clock: &impl Clock,
    services: &mut impl Services<Task = Job>,
  ) -> Result<(), Never> {
    let Ok(elapsed) = clock.elapsed();

    match elapsed.cmp(&CAPTURE_FOR) {
      Ordering::Equal | Ordering::Greater => {}
      Ordering::Less => match which.start(target, services) {
        Ok(child) => {
          self.workers.push(Worker {
            which,
            child,
            probe: Probe::Checking,
          });
          return Ok(());
        }
        Err(fault) => console_core_logging::warn!("console-resume: {fault}"),
      },
    }

    self.completed.push(Completion {
      which,
      result: Captured::Failed,
    });
    Ok(())
  }
}

#[doc = "Programs share the remaining capture budget after the other workers start."]
fn prepare_programs(
  state: State,
  action: Action,
  clock: &impl Clock,
  services: &mut impl Checkpoints,
) -> Result<Transition<State, Effect>, Never> {
  let Ok(elapsed) = clock.elapsed();
  let Ok(reason) = action.reason();
  let budget = CAPTURE_FOR.within_limits_subtract(elapsed);
  let result = match services.prepare_programs(reason, budget) {
    Ok(()) => Captured::Saved,
    Err(fault) => {
      console_core_logging::warn!("console-resume: preparing open programs: {fault}");
      Captured::Failed
    }
  };

  Ending::transition(
    state,
    Completion {
      which: Capture::Programs,
      result,
    },
  )
}

fn start_captures<Dependency: Services>(
  target: CaptureTarget<'_>,
  action: Action,
  clock: &impl Clock,
  services: &mut Dependency,
) -> Result<(State, Captures<Dependency::Task>), Never> {
  let Ok(initial) = Ending::initial_transition(&action, None);
  let mut state = initial.state;
  let mut captures = Captures {
    workers: Vec::new(),
    completed: Vec::new(),
  };

  for effect in initial.effects {
    match effect {
      Effect::Capture(Capture::Programs) => {
        let Ok(prepared) = prepare_programs(state, action, clock, services);
        state = prepared.state;

        for next in prepared.effects {
          let Ok(()) = captures.launch_effect(next, &target, clock, services);
        }
      }
      Effect::Capture(which @ (Capture::Displays | Capture::Music | Capture::Windows)) => {
        let Ok(()) = captures.launch(which, &target, clock, services);
      }
      Effect::End(_)
      | Effect::AtRisk(_)
      | Effect::ReportWindowFailure
      | Effect::ReportSetupFailure => {}
    }
  }

  Ok((state, captures))
}

fn take_snapshots(
  sessions: &Sessions,
  name: &str,
  action: Action,
  services: &mut impl Services,
) -> Result<Vec<Effect>, Unresumed> {
  let at = under(&sessions.at, name)?;
  let Ok(clock) = services.waiting_clock();
  let target = CaptureTarget {
    executable: services.executable(),
    at: &at,
    duplicates: sessions.duplicates,
  };
  let Ok((mut state, mut captures)) = start_captures(target, action, &clock, services);

  let Ok(elapsed) = clock.elapsed();
  let remaining = CAPTURE_FOR.within_limits_subtract(elapsed);
  let Ok(patience) = Schedule::asking_every(remaining, Duration::from_millis(10));
  wait_for_captures(&mut captures, patience, services)?;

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

  let coordination = console_core_time::Effect::run(
    Coordination::lock_for(Duration::from_secs(2)),
    services.coordination(),
  )?;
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

fn begin_shutdown(
  sessions: &Sessions,
  name: &str,
  (action, progress): (Action, Progress),
  coordination: Option<Coordination>,
  services: &mut impl Services,
) -> Result<(), Unresumed> {
  let Ok(shutdown) = status(&coordination, services);

  match shutdown {
    ShutdownStatus::Ending => match action {
      Action::Checkpoint => return Err(Unresumed::Setup(SetupFailure::SettingsCheckpoint)),
      Action::Logout | Action::Reboot | Action::Poweroff => return Ok(()),
    },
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

  apply_snapshot_effects(effects, coordination, notice, services)
}

fn apply_snapshot_effects<S: Services>(
  effects: Vec<Effect>,
  coordination: Option<Coordination>,
  notice: Option<LiveNotification<S::Notifications>>,
  services: &mut S,
) -> Result<(), Unresumed> {
  for effect in effects {
    let approved = approved_exit(effect, notice.as_ref().map(|_| ()), services)?;

    match approved {
      Some(action) => {
        let Ok(()) = release(coordination, services.coordination());
        return finish(action, notice, services);
      }
      None => {}
    }
  }

  Ok(())
}

fn approved_exit(
  effect: Effect,
  interactive: Option<()>,
  services: &mut impl Services,
) -> Result<Option<Action>, Unresumed> {
  match effect {
    Effect::End(action) => Ok(Some(action)),
    Effect::AtRisk(action) => {
      confirm_risk(action, interactive, services)?;
      Ok(Some(action))
    }
    Effect::ReportSetupFailure => Err(Unresumed::Setup(SetupFailure::SettingsCheckpoint)),
    Effect::ReportWindowFailure => Err(Unresumed::Windows(WindowsFailure::WindowCheckpoint)),
    Effect::Capture(_) => Ok(None),
  }
}

fn confirm_risk(
  action: Action,
  interactive: Option<()>,
  services: &mut impl Services,
) -> Result<(), Unresumed> {
  let Ok(question) = confirmation(action, interactive);
  let confirmed = match question {
    Some(verb) => match services.confirm_exit(verb) {
      Ok(status) => status.success().then_some(()),
      Err(fault) => {
        console_core_logging::warn!("asking to finish with unsaved work: {fault}");
        None
      }
    },
    None => None,
  };

  confirmed.ok_or_else(|| {
    Unresumed::Windows(WindowsFailure::Ending(
      "unsaved work may be at risk. Save it before trying again.".to_owned(),
    ))
  })
}

fn confirmation(action: Action, interactive: Option<()>) -> Result<Option<&'static str>, Never> {
  Ok(match (action, interactive) {
    (Action::Checkpoint, _) | (_, None) => None,
    (Action::Logout, Some(())) => Some("Log Out Anyway"),
    (Action::Reboot, Some(())) => Some("Restart Anyway"),
    (Action::Poweroff, Some(())) => Some("Shut Down Anyway"),
  })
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
    console_device_locations::LocalPlaces::run(already::mark())
  }
}

impl Coordination {
  #[doc = "Allow the active five-second capture and thirty-second confirmation to finish before treating the owner as stale."]
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn lock<Dependency: CoordinationServices>()
  -> impl console_core_time::Effect<Option<Self>, Unresumed, Dependency> {
    Self::lock_for(Duration::from_secs(40))
  }

  #[must_use = "this effect does nothing until it is run"]
  fn lock_for<Dependency: CoordinationServices>(
    budget: Duration,
  ) -> impl console_core_time::Effect<Option<Self>, Unresumed, Dependency> {
    move |services: &mut Dependency| Self::lock_with(services, budget)
  }

  fn lock_with(
    services: &mut impl CoordinationServices,
    budget: Duration,
  ) -> Result<Option<Self>, Unresumed> {
    let Ok(instance) = services.session_mark();

    let instance_2 = match instance {
      Some(matched_instance) => matched_instance,
      ::core::option::Option::None => return Ok(None),
    };

    Self::open_lock(&instance_2.with_extension("ending.lock"), services, budget).map(Some)
  }

  fn open_lock(
    at: &Path,
    services: &mut impl CoordinationServices,
    budget: Duration,
  ) -> Result<Self, Unresumed> {
    match at.parent() {
      Some(parent) => {
        console_core_time::Effect::run(filesystem::create_folders(parent), services.files())
          .map_err(|fault| Unresumed::File(FileFailure::Making(parent.to_owned(), fault)))?;
      }
      ::core::option::Option::None => {}
    }

    let lock = console_core_time::Effect::run(
      console_operating_system_atomic_writes::open_lock_file(at),
      services.files(),
    )
    .map_err(|fault| {
      Unresumed::Process(ProcessFailure::Unsaid(at.display().to_string(), fault))
    })?;
    Self::wait_for_lock(&lock, budget).map_err(|fault| {
      Unresumed::Process(ProcessFailure::Unsaid(at.display().to_string(), fault))
    })?;

    Ok(Self {
      _lock: lock,
      mark: at.with_extension("stamp"),
    })
  }

  fn wait_for_lock(mut lock: &File, budget: Duration) -> io::Result<()> {
    let Ok(schedule) = Schedule::asking_every(budget, Duration::from_millis(20));
    let acquired = LiveClock::run(console_operating_system_waiting::until_some_handed_result(
      schedule,
      &mut lock,
      |file| match console_core_time::Effect::run(filesystem::try_lock(), file) {
        Ok(()) => Ok(Some(())),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(fault)) => Err(fault),
      },
    ))?;
    acquired.ok_or_else(|| {
      io::Error::new(
        io::ErrorKind::TimedOut,
        "another checkpoint is still running",
      )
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
        console_operating_system_atomic_writes::whole(&self.mark, b""),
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

  #[test]
  fn contention_cannot_start_a_second_checkpoint_and_a_released_lock_recovers()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("resume-lease"),
    )?;
    let path = root.join("ending.lock");
    let result = assert_lock_recovery(&path);
    LocalFiles::run(filesystem::remove_folder_tree(root))?;
    result
  }

  fn assert_lock_recovery(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let first = LocalFiles::run(filesystem::open_nonblocking_lock_file(path))?;
    let next = LocalFiles::run(filesystem::open_nonblocking_lock_file(path))?;
    Coordination::wait_for_lock(&first, Duration::ZERO)?;
    let contended = Coordination::wait_for_lock(&next, Duration::ZERO);
    assert!(matches!(contended, Err(fault) if fault.kind() == io::ErrorKind::TimedOut));
    drop(first);
    Coordination::wait_for_lock(&next, Duration::ZERO)?;
    drop(next);
    Ok(())
  }

  fn saved(which: Capture) -> Result<Completion, Never> {
    Ok(Completion {
      which,
      result: Captured::Saved,
    })
  }

  #[test]
  fn window_capture_is_requested_once_after_programs_publish_their_launch_arguments() {
    let Ok(initial) = Ending::initial_transition(&Action::Reboot, None);
    assert_eq!(initial.effects, INITIAL_CAPTURES.map(Effect::Capture));
    assert!(!initial.effects.contains(&Effect::Capture(Capture::Windows)));
    let Ok(early) = saved(Capture::Windows);
    let Ok(ignored) = Ending::transition(initial.state, early);
    assert!(ignored.effects.is_empty());
    let Ok(ready) = saved(Capture::Programs);
    let Ok(prepared) = Ending::transition(ignored.state, ready);
    assert_eq!(prepared.effects, [Effect::Capture(Capture::Windows)]);
    let Ok(repeated) = saved(Capture::Programs);
    let Ok(duplicate) = Ending::transition(prepared.state, repeated);
    assert!(duplicate.effects.is_empty());
  }

  #[test]
  fn ending_waits_for_the_window_snapshot_and_all_prior_captures() {
    for [first, second, third, fourth] in [
      [
        Capture::Displays,
        Capture::Music,
        Capture::Programs,
        Capture::Windows,
      ],
      [
        Capture::Programs,
        Capture::Music,
        Capture::Windows,
        Capture::Displays,
      ],
    ] {
      let Ok(initial) = Ending::initial_transition(&Action::Reboot, None);
      let mut state = initial.state;

      for which in [first, second, third] {
        let Ok(completed) = saved(which);
        let Ok(waiting) = Ending::transition(state, completed);

        match which {
          Capture::Programs => assert_eq!(waiting.effects, [Effect::Capture(Capture::Windows)]),
          Capture::Displays | Capture::Music | Capture::Windows => {
            assert!(waiting.effects.is_empty())
          }
        }

        state = waiting.state;
      }

      let Ok(last_saved) = saved(fourth);
      let Ok(finished) = Ending::transition(state, last_saved);
      assert_eq!(finished.effects, [Effect::End(Action::Reboot)]);
      let Ok(third_again) = saved(third);
      let Ok(repeated) = Ending::transition(finished.state, third_again);
      assert!(repeated.effects.is_empty());
    }
  }

  #[test]
  fn logout_reports_a_failed_window_capture_instead_of_exiting() {
    let Ok(initial) = Ending::initial_transition(&Action::Logout, None);
    let Ok(programs_saved) = saved(Capture::Programs);
    let Ok(programs) = Ending::transition(initial.state, programs_saved);
    assert_eq!(programs.effects, [Effect::Capture(Capture::Windows)]);
    let Ok(windows) = Ending::transition(
      programs.state,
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

  #[test]
  fn a_failed_settings_capture_cannot_be_replaced_by_a_late_success() {
    let Ok(initial) = Ending::initial_transition(&Action::Checkpoint, None);
    let Ok(failed) = Ending::transition(
      initial.state,
      Completion {
        which: Capture::Displays,
        result: Captured::Failed,
      },
    );
    assert!(matches!(failed.effects.as_slice(), []));
    let mut state = failed.state;

    for which in [Capture::Displays, Capture::Music, Capture::Programs] {
      let Ok(done) = saved(which);
      let Ok(turn) = Ending::transition(state, done);
      state = turn.state;
    }

    let Ok(done) = saved(Capture::Windows);
    let Ok(finished) = Ending::transition(state, done);
    assert_eq!(finished.effects, [Effect::ReportSetupFailure]);
    let result =
      apply_snapshot_effects(finished.effects, None, None, &mut LocalEnding::default());
    assert!(matches!(
      result,
      Err(Unresumed::Setup(SetupFailure::SettingsCheckpoint))
    ));
  }

  #[test]
  fn an_unprotected_program_never_completes_an_exit_or_checkpoint() {
    for action in [
      Action::Logout,
      Action::Reboot,
      Action::Poweroff,
      Action::Checkpoint,
    ] {
      let Ok(initial) = Ending::initial_transition(&action, None);
      let mut state = initial.state;

      for which in [Capture::Displays, Capture::Music] {
        let Ok(done) = saved(which);
        let Ok(turn) = Ending::transition(state, done);
        assert!(turn.effects.is_empty());
        state = turn.state;
      }

      let Ok(blocked) = Ending::transition(
        state,
        Completion {
          which: Capture::Programs,
          result: Captured::Failed,
        },
      );
      assert_eq!(blocked.effects, [Effect::AtRisk(action)]);
      assert_eq!(confirmation(action, None), Ok(None));
    }

    assert_eq!(confirmation(Action::Checkpoint, Some(())), Ok(None));
    assert_eq!(
      confirmation(Action::Poweroff, Some(())),
      Ok(Some("Shut Down Anyway"))
    );
  }
}
