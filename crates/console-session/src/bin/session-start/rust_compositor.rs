//! Supervise an opted-in Console compositor login for the Linux user manager.
//!
//! The login creates the shared runtime directory so panels can start before
//! another service opens a session socket.

use console_core_time::DurationArithmetic;
use console_core_atomic_writes::filesystem::TemporaryPath;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_compositor::{native, session};
use console_core_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_core_external_programs::{Program, command_for};
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_never::Never;
use console_core_places::{LocalPlaces, Locations};
use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_core_time::Duration;
use console_operating_system::Effect;
use console_operating_system::latch::{self, LocalWakeups, Ready};
use console_operating_system::program_lifetime::{
  BoundToParent, LocalSignals, Shutdown, alongside,
};
use console_program_lifetime::LocalChildren;
use console_program_lifetime::{Cause, Exit, acquire_release};
use console_session::switching_compositor;
use console_waiting::clock::{LiveClock, SystemMonotonicClock};

pub(super) const TARGET: &str = "console-rust.target";
const IDLE_SERVICE: &str = "console-idle.service";
const DESKTOP: &str = "Console";
const SESSION_TYPE: &str = "XDG_SESSION_TYPE";
const CURRENT_DESKTOP: &str = "XDG_CURRENT_DESKTOP";
const SESSION_DESKTOP: &str = "XDG_SESSION_DESKTOP";
const RUNTIME: &str = "XDG_RUNTIME_DIR";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const STARTUP_RETRY: Duration = Duration::from_millis(100);
const IMPORT: &[&str] = &[
  session::DISPLAY,
  native::CONTROL_ENV,
  CURRENT_DESKTOP,
  SESSION_TYPE,
  SESSION_DESKTOP,
];

type Failure = Box<dyn std::error::Error>;

struct Runtime {
  #[doc = "Remove the old sockets before releasing the login lock."]
  _directory: TemporaryPath,
  _lock: File,
  display: PathBuf,
  control: PathBuf,
  xdisplay: Option<u16>,
}

impl Runtime {
  fn create(root: &Path) -> Result<Self, Failure> {
    let lock = LocalFiles::run(filesystem::open_lock_record(
      &root.join("console-rust-session.lock"),
      filesystem::LockRecord::CreateIfMissing,
    ))?;
    let held = hold_session(&lock);

    let () = held?;

    runtime_of(root, lock)
  }

  fn discover_xwayland(&mut self) -> io::Result<()> {
    let number = xdisplay_text(&self.display.with_extension("xdisplay"))?;

    match number {
      Some(text) => self.record_display(&text),
      None => Ok(()),
    }
  }

  fn record_display(&mut self, number: &str) -> io::Result<()> {
    let digits = number
      .strip_prefix(':')
      .ok_or_else(|| io::Error::other("invalid Xwayland display record"))?;
    let display = digits.parse::<u16>().map_err(io::Error::other)?;

    self.xdisplay = Some(display);

    Ok(())
  }

  fn place(&self, command: &mut Command) -> Result<(), Never> {
    command
      .env(session::DISPLAY, &self.display)
      .env(native::CONTROL_ENV, &self.control)
      .env(CURRENT_DESKTOP, DESKTOP)
      .env(SESSION_TYPE, "wayland")
      .env(SESSION_DESKTOP, "console-rust")
      .env_remove(session::SIGNATURE)
      .env_remove("WAYLAND_SOCKET")
      .env_remove("DISPLAY")
      .env_remove("XAUTHORITY");

    match self.xdisplay {
      Some(number) => {
        command
          .env("DISPLAY", format!(":{number}"))
          .env("XAUTHORITY", self.display.with_extension("xauthority"));
      }
      None => {}
    }

    Ok(())
  }
}

struct Invocation<'argument> {
  compositor: &'argument Path,
  output: Output<'argument>,
  lock_recovery: Option<&'argument Path>,
}

enum Output<'argument> {
  Headless,
  KernelDisplay(&'argument Path),
  Framebuffer(&'argument Path),
}

impl Output<'_> {
  fn add_to(&self, command: &mut Command) -> Result<(), Never> {
    let _command = match self {
      Self::Headless => command.arg("--headless"),
      Self::KernelDisplay(card) => command.arg("--native-kms").arg(card),
      Self::Framebuffer(device) => command.arg("--native").arg(device),
    };

    Ok(())
  }
}

enum IdleStartup {
  Automatic,
  Manual,
}

const COMPOSITOR_USAGE: &str = "usage: session-start [--compositor SERVICE [--lock-recovery PROGRAM] (--native-kms CARD | --native FRAMEBUFFER | --headless)]";

struct Opened<'argument> {
  option: &'argument OsString,
  compositor: &'argument OsString,
  rest: &'argument [OsString],
}

impl<'argument> Invocation<'argument> {
  fn parse(arguments: &'argument [OsString]) -> Result<Self, Failure> {
    let opened = open_arguments(arguments)?;
    let recovered = recovery_args(opened.rest)?;
    let (lock_recovery, output_args) = recovered;
    let output = output_of(opened.option, output_args)?;

    Ok(Self {
      compositor: Path::new(opened.compositor),
      output,
      lock_recovery,
    })
  }
}

fn open_arguments(arguments: &[OsString]) -> Result<Opened<'_>, Failure> {
  match arguments {
    [flag, program, remaining @ ..] => Ok(Opened {
      option: flag,
      compositor: program,
      rest: remaining,
    }),
    _ => Err(Failure::from(COMPOSITOR_USAGE)),
  }
}

fn recovery_args(
  rest: &[OsString],
) -> Result<(Option<&Path>, &[OsString]), Failure> {
  match rest {
    [flag, program, remaining @ ..] => recovery_flag(flag, program, remaining, rest),
    [] | [_] => Ok((None, rest)),
  }
}

fn recovery_flag<'a>(
  flag: &OsString,
  program: &'a OsString,
  remaining: &'a [OsString],
  rest: &'a [OsString],
) -> Result<(Option<&'a Path>, &'a [OsString]), Failure> {
  match flag.to_str() {
    Some("--lock-recovery") => {
      let Ok(path) = absolute(Path::new(program));
      let recovery = path.ok_or(COMPOSITOR_USAGE)?;

      Ok((Some(recovery), remaining))
    }
    Some(_) | None => Ok((None, rest)),
  }
}

fn output_of<'a>(option: &OsString, output_args: &'a [OsString]) -> Result<Output<'a>, Failure> {
  match (option.to_str(), output_args) {
    (Some("--compositor"), [flag]) => headless_output(flag),
    (Some("--compositor"), [mode, device]) => device_output(mode, device),
    (Some(_), _) | (None, _) => Err(Failure::from(COMPOSITOR_USAGE)),
  }
}

fn headless_output(flag: &OsString) -> Result<Output<'static>, Failure> {
  match flag.to_str() {
    Some("--headless") => Ok(Output::Headless),
    Some(_) | None => Err(Failure::from(COMPOSITOR_USAGE)),
  }
}

fn device_output<'a>(mode: &OsString, device: &'a OsString) -> Result<Output<'a>, Failure> {
  let Ok(at) = absolute(Path::new(device));
  let path = at.ok_or(COMPOSITOR_USAGE)?;

  match mode.to_str() {
    Some("--native-kms") => Ok(Output::KernelDisplay(path)),
    Some("--native") => Ok(Output::Framebuffer(path)),
    Some(_) | None => Err(Failure::from(COMPOSITOR_USAGE)),
  }
}

fn hold_session(lock: &File) -> Result<(), Failure> {
  match run_shared(filesystem::try_lock(), lock) {
    Ok(()) => Ok(()),
    Err(TryLockError::WouldBlock) => Err(Failure::from(
      "the Rust compositor login is already starting or active",
    )),
    Err(TryLockError::Error(fault)) => Err(Failure::from(fault)),
  }
}

fn runtime_of(root: &Path, lock: File) -> Result<Runtime, Failure> {
  LocalFiles::run(filesystem::create_folders(&root.join("console")))?;

  let directory = LocalTemporaryDirectories::run(private_under(root, "wl"))?;
  let display = directory.join("w");
  let Ok(control) = native::control_path(&display);
  let Ok(runtime) = TemporaryPath::directory(directory, |_, fault| {
    console_core_logging::warn!("removing compositor runtime directory: {fault}")
  });

  Ok(Runtime {
    _directory: runtime,
    _lock: lock,
    display,
    control,
    xdisplay: None,
  })
}

fn xdisplay_text(path: &Path) -> io::Result<Option<String>> {
  match LocalFiles::run(filesystem::read_text(path)) {
    Ok(text) => Ok(Some(text)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

fn absolute(path: &Path) -> Result<Option<&Path>, Never> {
  Ok(match path.components().next() {
    Some(Component::RootDir) => Some(path),
    Some(_) | None => None,
  })
}

fn wear_theme() -> Result<(), Never> {
  Ok(match console_operating_system_palette::wear::here() {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("session-start: wearing the theme: {fault}");
    }
  })
}

fn idle_of(invocation: &Invocation<'_>) -> Result<IdleStartup, Never> {
  Ok(match (invocation.lock_recovery, &invocation.output) {
    (Some(_), Output::KernelDisplay(_)) => IdleStartup::Automatic,
    (None, _) | (Some(_), Output::Headless | Output::Framebuffer(_)) => IdleStartup::Manual,
  })
}

fn compositor_root() -> Result<PathBuf, Failure> {
  let Ok(runtime_directory) = LocalPlaces::run(console_core_places::runtime());
  let root =
    runtime_directory.ok_or("XDG_RUNTIME_DIR must be an absolute path for the compositor login");

  root.map_err(Failure::from)
}

fn accept_legacy(legacy: ExitStatus) -> Result<(), Failure> {
  match legacy.code() {
    Some(0) => Err(Failure::from(
      "the Console desktop is already running on Hyprland",
    )),
    Some(3 | 4) => Ok(()),
    Some(_) | None => Err(Failure::from(format!(
      "could not check the existing Console session ({legacy})"
    ))),
  }
}

fn arm_xwayland(command: &mut Command, xwayland: Option<&str>) -> Result<(), Never> {
  Ok(match xwayland {
    Some("0") => {}
    Some(_) | None => {
      command.arg("--xwayland");
    }
  })
}

fn arm_recovery(command: &mut Command, recovery: Option<&Path>) -> Result<(), Never> {
  Ok(match recovery {
    Some(program) => {
      command.arg("--lock-recovery").arg(program);
    }
    None => {}
  })
}

fn prepared_command(
  invocation: &Invocation<'_>,
  runtime: &mut Runtime,
) -> Result<Command, Never> {
  let Ok(mut command) = command_for(invocation.compositor);

  let Ok(()) = runtime.place(&mut command);
  let Ok(xwayland) = LocalPlaces.variable_text("CONSOLE_XWAYLAND");

  let Ok(()) = arm_xwayland(&mut command, xwayland.as_deref());
  let Ok(()) = arm_recovery(&mut command, invocation.lock_recovery);

  let Ok(()) = invocation.output.add_to(&mut command);

  command.arg(&runtime.display).stdin(Stdio::null());

  Ok(command)
}

fn launch_compositor(
  invocation: &Invocation<'_>,
  mut runtime: Runtime,
  idle: IdleStartup,
) -> Result<(), Failure> {
  let stops = console_signals::stop_pipe()?;
  let Ok(command) = prepared_command(invocation, &mut runtime);
  let Ok(compositor) = acquire_release(
    |(launch, _): &mut (Command, Runtime)| alongside().run(launch).map_err(Failure::from),
    |mut child: BoundToParent, _exit: &Exit<(), Failure>| stop_compositor(&mut child),
  );
  let exited = compositor.scoped(&mut (command, runtime), |(_, session_runtime), child| {
    boot(session_runtime, child, stops.as_fd(), idle)
  });

  match exited {
    Exit::Success(()) => Ok(()),
    Exit::Failure(fault) => Err(Failure::from(fault.to_string())),
  }
}

pub(super) fn start(arguments: &[OsString]) -> Result<(), Failure> {
  let invocation = Invocation::parse(arguments)?;

  let Ok(()) = wear_theme();

  let Ok(idle) = idle_of(&invocation);
  let root = compositor_root()?;
  let runtime = Runtime::create(&root)?;
  let legacy = manager(&["is-active", "--quiet", console_session::TARGET], None)?;
  let accepted = accept_legacy(legacy);

  let () = accepted?;

  launch_compositor(&invocation, runtime, idle)
}

fn boot(
  runtime: &mut Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  idle: IdleStartup,
) -> Exit<(), Failure> {
  match LocalSignals::run(child.exit_descriptor()) {
    Ok(exited) => after_descriptor(runtime, child, stopped, idle, exited.as_fd()),
    Err(fault) => Exit::Failure(Cause::Fail(Failure::from(fault))),
  }
}

fn after_descriptor(
  runtime: &mut Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  idle: IdleStartup,
  exit: BorrowedFd<'_>,
) -> Exit<(), Failure> {
  match ready(runtime, child, stopped, exit) {
    Ok(Startup::Ready) => publish(runtime, child, stopped, idle, exit),
    Ok(Startup::Interrupted) => Exit::Success(()),
    Err(fault) => Exit::Failure(Cause::Fail(fault)),
  }
}

fn publish(
  runtime: &mut Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  idle: IdleStartup,
  exit: BorrowedFd<'_>,
) -> Exit<(), Failure> {
  match runtime.discover_xwayland() {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("Xwayland environment unavailable: {fault}"),
  }

  match record_control(runtime) {
    Ok(()) => run_desktop(runtime, child, stopped, idle, exit),
    Err(fault) => Exit::Failure(Cause::Fail(fault)),
  }
}

fn run_desktop(
  runtime: &mut Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  idle: IdleStartup,
  exit: BorrowedFd<'_>,
) -> Exit<(), Failure> {
  let Ok(target) = acquire_release(
    |_: &mut &mut BoundToParent| Ok(()),
    |(), _: &Exit<(), Failure>| stop_target(),
  );
  let mut running = child;

  target.scoped(&mut running, |compositor, ()| {
    target_exit(runtime, idle, compositor, stopped, exit)
  })
}

fn target_exit(
  runtime: &Runtime,
  idle: IdleStartup,
  compositor: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exit: BorrowedFd<'_>,
) -> Exit<(), Failure> {
  let result = match start_target(runtime, idle) {
    Ok(()) => until_exit(compositor, stopped, exit),
    Err(fault) => Err(fault),
  };

  match result {
    Ok(()) => Exit::Success(()),
    Err(fault) => Exit::Failure(Cause::Fail(fault)),
  }
}

fn record_control(runtime: &Runtime) -> Result<(), Failure> {
  let Ok(switch_path) = switching_compositor::socket().run(&mut LocalPlaces);
  let socket = match switch_path {
    Some(socket) => socket,
    None => return Ok(()),
  };
  let at = socket.with_extension(switching_compositor::CONTROL_RECORD);
  let control = runtime
    .control
    .to_str()
    .ok_or("the compositor control path must be UTF-8")?;
  LocalFiles::run(console_core_atomic_writes::whole(&at, control.as_bytes()))?;

  Ok(())
}

enum Startup {
  Ready,
  Interrupted,
}

enum Probe {
  Continue,
  Done(Startup),
  TimedOut,
}

fn ready(
  runtime: &Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
) -> Result<Startup, Failure> {
  let Ok(started) = SystemMonotonicClock::observe();

  for _attempt in 0..100 {
    let probed = probe_once(runtime, child, stopped, exited, started);
    let step = probed?;

    match step {
      Probe::Continue => {}
      Probe::Done(startup) => return Ok(startup),
      Probe::TimedOut => break,
    }
  }

  Err(Failure::from(
    "the compositor did not become ready before the login timeout",
  ))
}

fn probe_once(
  runtime: &Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  started: std::time::Instant,
) -> Result<Probe, Failure> {
  let before = LocalWakeups::run(latch::wait(stopped, Some(exited), Some(Duration::ZERO)))?;
  let early = early_ready(before, child)?;

  match early {
    Probe::Continue => after_elapsed(runtime, child, stopped, exited, started),
    Probe::Done(_) | Probe::TimedOut => Ok(early),
  }
}

fn early_ready(before: Ready, child: &mut BoundToParent) -> Result<Probe, Failure> {
  match before {
    Ready::Stopped => Ok(Probe::Done(Startup::Interrupted)),
    Ready::Readable => early_exit(child).map(Probe::Done),
    Ready::Elapsed => Ok(Probe::Continue),
  }
}

fn after_elapsed(
  runtime: &Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  started: std::time::Instant,
) -> Result<Probe, Failure> {
  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);

  match elapsed.cmp(&STARTUP_TIMEOUT) {
    Ordering::Less => workspace_or_pause(runtime, child, stopped, exited, started),
    Ordering::Equal | Ordering::Greater => Ok(Probe::TimedOut),
  }
}

fn workspace_or_pause(
  runtime: &Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  started: std::time::Instant,
) -> Result<Probe, Failure> {
  let response =
    console_compositor::native::LocalDatagrams::run(native::workspace_state(&runtime.control));
  let Ok(after_probe) = SystemMonotonicClock::elapsed_since(started);

  match after_probe.cmp(&STARTUP_TIMEOUT) {
    Ordering::Less => classify_response(response, child, stopped, exited, after_probe),
    Ordering::Equal | Ordering::Greater => Ok(Probe::TimedOut),
  }
}

fn classify_response<State>(
  response: Result<State, native::Error>,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  after_probe: Duration,
) -> Result<Probe, Failure> {
  match response {
    Ok(_state) => Ok(Probe::Done(Startup::Ready)),
    Err(native::Error::Io(fault)) => retry_io(fault, child, stopped, exited, after_probe),
    Err(fault) => Err(Failure::from(fault)),
  }
}

fn retry_io(
  fault: io::Error,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  after_probe: Duration,
) -> Result<Probe, Failure> {
  let Ok(recovery) = retryable_probe(fault.kind());

  match recovery {
    ProbeFailure::Starting => {
      console_core_logging::trace!("waiting for the compositor control socket: {fault}");

      pause_for(child, stopped, exited, after_probe)
    }
    ProbeFailure::Failed => Err(Failure::from(native::Error::Io(fault))),
  }
}

fn pause_for(
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
  after_probe: Duration,
) -> Result<Probe, Failure> {
  let pause = STARTUP_TIMEOUT
    .within_limits_subtract(after_probe)
    .min(STARTUP_RETRY);
  let next = LocalWakeups::run(latch::wait(stopped, Some(exited), Some(pause)))?;

  match next {
    Ready::Stopped => Ok(Probe::Done(Startup::Interrupted)),
    Ready::Readable => early_exit(child).map(Probe::Done),
    Ready::Elapsed => Ok(Probe::Continue),
  }
}

enum ProbeFailure {
  Starting,
  Failed,
}

fn retryable_probe(kind: io::ErrorKind) -> Result<ProbeFailure, Never> {
  let starting = matches!(
    kind,
    io::ErrorKind::NotFound
      | io::ErrorKind::ConnectionRefused
      | io::ErrorKind::TimedOut
      | io::ErrorKind::WouldBlock
  );

  Ok(match starting.then_some(ProbeFailure::Starting) {
    Some(retryable) => retryable,
    None => ProbeFailure::Failed,
  })
}

fn early_exit(child: &mut BoundToParent) -> Result<Startup, Failure> {
  let observed = LocalChildren::run(child.try_wait())?;

  Err(match observed {
    Some(status) => Failure::from(format!(
      "the compositor exited before the desktop started ({status})"
    )),
    None => Failure::from("the compositor exit descriptor became readable during startup"),
  })
}

fn until_exit(
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
) -> Result<(), Failure> {
  let wake = LocalWakeups::run(latch::wait(stopped, Some(exited), None))?;

  match wake {
    Ready::Stopped => Ok(()),
    Ready::Readable => child_status(child),
    Ready::Elapsed => Err(Failure::from(
      "waiting for the compositor ended without an exit or stop request",
    )),
  }
}

fn child_status(child: &mut BoundToParent) -> Result<(), Failure> {
  let observed = LocalChildren::run(child.try_wait())?;
  let status = observed.ok_or(
    "the compositor exit descriptor became readable while the compositor was running",
  )?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Failure::from(format!("the compositor exited ({status})"))),
  }
}

enum SwitchSocket {
  Present,
  Absent,
}

impl From<bool> for SwitchSocket {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

fn environment_lists(runtime: &Runtime) -> Result<(Vec<&str>, Vec<&str>), Never> {
  let mut clear = vec![
    "unset-environment",
    session::SIGNATURE,
    "WAYLAND_SOCKET",
    "DISPLAY",
    "XAUTHORITY",
  ];
  let mut import = vec!["import-environment", RUNTIME];

  import.extend_from_slice(IMPORT);
  import.extend(
    runtime
      .xdisplay
      .iter()
      .flat_map(|_display| ["DISPLAY", "XAUTHORITY"]),
  );

  let Ok(switch_path) = switching_compositor::socket().run(&mut LocalPlaces);

  match SwitchSocket::from(switch_path.is_some()) {
    SwitchSocket::Present => import.push(switching_compositor::SOCKET),
    SwitchSocket::Absent => clear.push(switching_compositor::SOCKET),
  }

  Ok((clear, import))
}

fn apply_environment(
  clear: &[&str],
  import: &[&str],
  runtime: &Runtime,
) -> Result<(), Failure> {
  let cleared = manager(clear, None)?;
  let cleared_ok = require_success(cleared, "clearing the old display environment");

  let () = cleared_ok?;

  let restoring = start_display_restore(runtime);
  let imported = manager(import, Some(runtime))?;
  let imported_ok = require_success(imported, "importing the Rust compositor environment");

  let () = imported_ok?;

  let Ok(()) = finish_display_restore(restoring);

  Ok(())
}

fn start_idle(idle: IdleStartup) -> Result<(), Failure> {
  match idle {
    IdleStartup::Automatic => {
      let started_idle = manager(&["start", "--no-block", IDLE_SERVICE], None)?;

      require_success(started_idle, "starting Console idle for the KMS session")
    }
    IdleStartup::Manual => Ok(()),
  }
}

fn start_target(runtime: &Runtime, idle: IdleStartup) -> Result<(), Failure> {
  let Ok((clear, import)) = environment_lists(runtime);
  let applied = apply_environment(&clear, &import, runtime);

  let () = applied?;

  let started = manager(&["restart", "--no-block", TARGET], None)?;
  let begun = require_success(started, "starting the Rust compositor desktop");

  let () = begun?;

  start_idle(idle)
}

fn start_display_restore(runtime: &Runtime) -> io::Result<BoundToParent> {
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Scale.command());
  let Ok(()) = runtime.place(&mut command);
  command.arg("apply").stdin(Stdio::null());

  alongside().run(&mut command)
}

fn finish_display_restore(started: io::Result<BoundToParent>) -> Result<(), Never> {
  let outcome = started.and_then(|mut child| LiveClock::run(child.wait()));

  match outcome {
    Ok(status) => match status.code() {
      Some(0) => {}
      Some(_) | None => {
        console_core_logging::warn!("restoring display settings returned {status}")
      }
    },
    Err(fault) => console_core_logging::warn!("could not restore display settings: {fault}"),
  }

  Ok(())
}

fn stop_target() -> Result<(), Failure> {
  let stop = manager(&["stop", TARGET], None)
    .and_then(|status| require_success(status, "stopping the Rust compositor desktop"));
  let mut unset = vec!["unset-environment"];
  unset.extend_from_slice(IMPORT);
  unset.extend(["DISPLAY", "XAUTHORITY"]);
  unset.push(switching_compositor::SOCKET);
  let cleared = manager(&unset, None)
    .and_then(|status| require_success(status, "clearing the Rust compositor environment"));

  match (stop, cleared) {
    (Ok(()), Ok(())) => Ok(()),
    (Err(fault), Ok(())) | (Ok(()), Err(fault)) => Err(fault),
    (Err(stopping), Err(clearing)) => Err(Failure::from(format!("{stopping}, then {clearing}"))),
  }
}

fn manager(arguments: &[&str], environment: Option<&Runtime>) -> Result<ExitStatus, Failure> {
  let Ok(mut command) = Program::Systemctl.command();
  command.arg("--user").args(arguments);

  match environment {
    Some(runtime) => {
      let Ok(()) = runtime.place(&mut command);
    }
    None => {}
  }

  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut command,
  )?;

  Ok(status)
}

fn require_success(status: ExitStatus, operation: &str) -> Result<(), Failure> {
  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Failure::from(format!("{operation} failed ({status})"))),
  }
}

fn stop_compositor(child: &mut BoundToParent) -> Result<(), Failure> {
  let _status = LocalSignals::run(child.shutdown(Shutdown {
    grace: Duration::from_secs(3),
    reap: Duration::from_secs(2),
  }))?;

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn shown(command: &Command, key: &str) -> Result<Option<OsString>, Never> {
    use std::ffi::OsStr;

    Ok(
      command
        .get_envs()
        .find(|(name, _)| *name == OsStr::new(key))
        .and_then(|(_, value)| value.map(OsString::from)),
    )
  }

  fn reject_remote(runtime: &mut Runtime) -> Result<(), Failure> {
    match runtime.discover_xwayland() {
      Ok(()) => Err(Failure::from("accepted remote display")),
      Err(rejected) => {
        assert_eq!(rejected.kind(), io::ErrorKind::Other);

        Ok(())
      }
    }
  }

  fn check_local_display(runtime: &mut Runtime, command: &mut Command) -> Result<(), Failure> {
    runtime.discover_xwayland()?;

    let Ok(()) = runtime.place(command);

    let Ok(display) = shown(command, "DISPLAY");
    let Ok(authority) = shown(command, "XAUTHORITY");

    assert_eq!(display, None);
    assert_eq!(authority, None);

    let record = runtime.display.with_extension("xdisplay");

    LocalFiles::run(console_core_atomic_writes::whole(&record, b"other-host:1"))?;

    let rejected = reject_remote(runtime);

    let () = rejected?;

    LocalFiles::run(console_core_atomic_writes::whole(&record, b":42"))?;
    runtime.discover_xwayland()?;

    let Ok(()) = runtime.place(command);

    let Ok(local_display) = shown(command, "DISPLAY");
    let Ok(local_authority) = shown(command, "XAUTHORITY");

    assert_eq!(local_display, Some(OsString::from(":42")));
    assert_eq!(
      local_authority,
      Some(
        runtime
          .display
          .with_extension("xauthority")
          .into_os_string()
      )
    );

    Ok(())
  }

  #[test]
  fn login_exports_only_its_own_local_x_display() -> Result<(), Failure> {
    use console_core_temporary_directories::private;

    let directory = LocalTemporaryDirectories::run(private("x11-login"))?;
    let mut runtime = Runtime::create(&directory)?;
    let Ok(mut command) = command_for("session-client");

    command
      .env("DISPLAY", ":99")
      .env("XAUTHORITY", "outer-session");

    let checked = check_local_display(&mut runtime, &mut command);

    let () = checked?;

    drop(runtime);
    LocalFiles::run(filesystem::remove_folder_tree(directory))?;

    Ok(())
  }

  #[test]
  fn login_passes_the_device_path_through_to_the_compositor() -> Result<(), Failure> {
    use std::os::unix::ffi::OsStringExt;

    let device = OsString::from_vec(b"/dev/dri/card\xff".to_vec());
    let arguments = [
      OsString::from("--compositor"),
      OsString::from("service"),
      OsString::from("--lock-recovery"),
      OsString::from("/bin/recovery"),
      OsString::from("--native-kms"),
      device.clone(),
    ];
    let invocation = Invocation::parse(&arguments)?;
    let Ok(mut command) = command_for(invocation.compositor);
    let Ok(()) = invocation.output.add_to(&mut command);

    assert_eq!(invocation.lock_recovery, Some(Path::new("/bin/recovery")));
    assert!(
      command
        .get_args()
        .eq(["--native-kms".as_ref(), device.as_os_str()])
    );

    Ok(())
  }

  #[test]
  fn login_rejects_relative_device_and_recovery_paths() {
    let relative_device = ["--compositor", "service", "--native", "dev/fb0"].map(OsString::from);
    let relative_recovery = [
      "--compositor",
      "service",
      "--lock-recovery",
      "recovery",
      "--headless",
    ]
    .map(OsString::from);

    assert!(matches!(
      Invocation::parse(&relative_device),
      Err(_relative_path)
    ));
    assert!(matches!(
      Invocation::parse(&relative_recovery),
      Err(_relative_path)
    ));
  }
}
