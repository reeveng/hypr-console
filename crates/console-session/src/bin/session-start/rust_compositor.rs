//! Supervise an opted-in Console compositor login for the Linux user manager.
//!
//! The login creates the shared runtime directory so panels can start before
//! another service opens a session socket.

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
use console_operating_system_linux::Effect;
use console_operating_system_linux::latch::{self, LocalWakeups, Ready};
use console_operating_system_process_supervision_local::{
  BoundToParent, LocalSignals, alongside,
};
use console_program_lifetime::LocalChildren;
use console_program_lifetime::{Cause, Exit, acquire_release};
use console_session::switching_compositor;
use console_signals::Signal;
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

    match run_shared(filesystem::try_lock(), &lock) {
      Ok(()) => {}
      Err(TryLockError::WouldBlock) => {
        return Err(Failure::from(
          "the Rust compositor login is already starting or active",
        ));
      }
      Err(TryLockError::Error(fault)) => return Err(Failure::from(fault)),
    }

    LocalFiles::run(filesystem::create_folders(&root.join("console")))?;
    let directory = LocalTemporaryDirectories::run(private_under(root, "wl"))?;
    let display = directory.join("w");
    let Ok(control) = native::control_path(&display);
    let Ok(runtime) = TemporaryPath::directory(directory, |_, fault| {
      console_core_logging::warn!("removing compositor runtime directory: {fault}")
    });

    Ok(Self {
      _directory: runtime,
      _lock: lock,
      display,
      control,
      xdisplay: None,
    })
  }

  fn discover_xwayland(&mut self) -> io::Result<()> {
    let path = self.display.with_extension("xdisplay");
    let number = match LocalFiles::run(filesystem::read_text(&path)) {
      Ok(text) => text,
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => return Err(fault),
      },
    };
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

impl<'argument> Invocation<'argument> {
  fn parse(arguments: &'argument [OsString]) -> Result<Self, Failure> {
    const USAGE: &str = "usage: session-start [--compositor SERVICE [--lock-recovery PROGRAM] (--native-kms CARD | --native FRAMEBUFFER | --headless)]";
    let (option, compositor, rest) = match arguments {
      [flag, program, remaining @ ..] => (flag, program, remaining),
      _ => return Err(Failure::from(USAGE)),
    };
    let (lock_recovery, output_args) = match rest {
      [flag, program, remaining @ ..] => match flag.to_str() {
        Some("--lock-recovery") => {
          let Ok(path) = absolute(Path::new(program));
          let recovery = path.ok_or(USAGE)?;

          (Some(recovery), remaining)
        }
        Some(_) | None => (None, rest),
      },
      [] | [_] => (None, rest),
    };
    let output = match (option.to_str(), output_args) {
      (Some("--compositor"), [flag]) => match flag.to_str() {
        Some("--headless") => Output::Headless,
        Some(_) | None => return Err(Failure::from(USAGE)),
      },
      (Some("--compositor"), [mode, device]) => {
        let Ok(at) = absolute(Path::new(device));
        let path = at.ok_or(USAGE)?;

        match mode.to_str() {
          Some("--native-kms") => Output::KernelDisplay(path),
          Some("--native") => Output::Framebuffer(path),
          Some(_) | None => return Err(Failure::from(USAGE)),
        }
      }
      (Some(_), _) | (None, _) => return Err(Failure::from(USAGE)),
    };

    Ok(Self {
      compositor: Path::new(compositor),
      output,
      lock_recovery,
    })
  }
}

fn absolute(path: &Path) -> Result<Option<&Path>, Never> {
  Ok(match path.components().next() {
    Some(Component::RootDir) => Some(path),
    Some(_) | None => None,
  })
}

pub(super) fn start(arguments: &[OsString]) -> Result<(), Failure> {
  let invocation = Invocation::parse(arguments)?;
  let idle = match (invocation.lock_recovery, &invocation.output) {
    (Some(_), Output::KernelDisplay(_)) => IdleStartup::Automatic,
    (None, _) | (Some(_), Output::Headless | Output::Framebuffer(_)) => IdleStartup::Manual,
  };
  let Ok(runtime_directory) = LocalPlaces::run(console_core_places::runtime());
  let root = runtime_directory
    .ok_or("XDG_RUNTIME_DIR must be an absolute path for the compositor login")?;
  let runtime = Runtime::create(&root)?;
  let legacy = manager(&["is-active", "--quiet", console_session::TARGET], None)?;

  match legacy.code() {
    Some(0) => {
      return Err(Failure::from(
        "the Console desktop is already running on Hyprland",
      ));
    }
    Some(3 | 4) => {}
    Some(_) | None => {
      return Err(Failure::from(format!(
        "could not check the existing Console session ({legacy})"
      )));
    }
  }

  let stops = console_signals::stop_pipe()?;
  let Ok(mut command) = command_for(invocation.compositor);
  let Ok(()) = runtime.place(&mut command);

  let Ok(xwayland) = LocalPlaces.variable_text("CONSOLE_XWAYLAND");

  match xwayland.as_deref() {
    Some("0") => {}
    Some(_) | None => {
      command.arg("--xwayland");
    }
  }

  match invocation.lock_recovery {
    Some(program) => {
      command.arg("--lock-recovery").arg(program);
    }
    None => {}
  }

  let Ok(()) = invocation.output.add_to(&mut command);
  command.arg(&runtime.display).stdin(Stdio::null());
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

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the acquired compositor's scope consumes Exit and distinguishes failure, interruption, and success"
  )
)]
fn boot(
  runtime: &mut Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  idle: IdleStartup,
) -> Exit<(), Failure> {
  let exited = match LocalSignals::run(child.exit_descriptor()) {
    Ok(descriptor) => descriptor,
    Err(fault) => return Exit::Failure(Cause::Fail(Failure::from(fault))),
  };
  let exit = exited.as_fd();

  match ready(runtime, child, stopped, exit) {
    Ok(Startup::Ready) => {}
    Ok(Startup::Interrupted) => return Exit::Success(()),
    Err(fault) => return Exit::Failure(Cause::Fail(fault)),
  }

  match runtime.discover_xwayland() {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("Xwayland environment unavailable: {fault}"),
  }

  match record_control(runtime) {
    Ok(()) => {}
    Err(fault) => return Exit::Failure(Cause::Fail(fault)),
  }

  let Ok(target) = acquire_release(
    |_: &mut &mut BoundToParent| Ok(()),
    |(), _: &Exit<(), Failure>| stop_target(),
  );
  let mut running = child;
  target.scoped(&mut running, |compositor, ()| {
    let result = match start_target(runtime, idle) {
      Ok(()) => until_exit(compositor, stopped, exit),
      Err(fault) => Err(fault),
    };

    match result {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    }
  })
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

fn ready(
  runtime: &Runtime,
  child: &mut BoundToParent,
  stopped: BorrowedFd<'_>,
  exited: BorrowedFd<'_>,
) -> Result<Startup, Failure> {
  let Ok(started) = SystemMonotonicClock::observe();

  for _attempt in 0..100 {
    let before_probe =
      LocalWakeups::run(latch::wait(stopped, Some(exited), Some(Duration::ZERO)))?;

    match before_probe {
      Ready::Stopped => return Ok(Startup::Interrupted),
      Ready::Readable => return early_exit(child),
      Ready::Elapsed => {}
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);

    match elapsed.cmp(&STARTUP_TIMEOUT) {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => break,
    }

    let response =
      console_compositor::native::LocalDatagrams::run(native::workspace_state(&runtime.control));
    let Ok(after_probe) = SystemMonotonicClock::elapsed_since(started);

    match after_probe.cmp(&STARTUP_TIMEOUT) {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => break,
    }

    match response {
      Ok(_state) => return Ok(Startup::Ready),
      Err(native::Error::Io(fault)) => {
        let Ok(recovery) = retryable_probe(fault.kind());

        match recovery {
          ProbeFailure::Starting => {
            console_core_logging::trace!("waiting for the compositor control socket: {fault}");
          }
          ProbeFailure::Failed => return Err(Failure::from(native::Error::Io(fault))),
        }
      }
      Err(fault) => return Err(Failure::from(fault)),
    }

    let pause = STARTUP_TIMEOUT
      .saturating_sub(after_probe)
      .min(STARTUP_RETRY);
    let next = LocalWakeups::run(latch::wait(stopped, Some(exited), Some(pause)))?;

    match next {
      Ready::Stopped => return Ok(Startup::Interrupted),
      Ready::Readable => return early_exit(child),
      Ready::Elapsed => {}
    }
  }

  Err(Failure::from(
    "the compositor did not become ready before the login timeout",
  ))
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
    Ready::Readable => {
      let observed = LocalChildren::run(child.try_wait())?;
      let status = observed.ok_or(
        "the compositor exit descriptor became readable while the compositor was running",
      )?;

      match status.code() {
        Some(0) => Ok(()),
        Some(_) | None => Err(Failure::from(format!("the compositor exited ({status})"))),
      }
    }
    Ready::Elapsed => Err(Failure::from(
      "waiting for the compositor ended without an exit or stop request",
    )),
  }
}

fn start_target(runtime: &Runtime, idle: IdleStartup) -> Result<(), Failure> {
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

  match switch_path {
    Some(_socket) => import.push(switching_compositor::SOCKET),
    None => clear.push(switching_compositor::SOCKET),
  }

  let cleared = manager(&clear, None)?;
  require_success(cleared, "clearing the old display environment")?;
  let restoring = start_display_restore(runtime);
  let imported = manager(&import, Some(runtime))?;
  require_success(imported, "importing the Rust compositor environment")?;
  let Ok(()) = finish_display_restore(restoring);
  let started = manager(&["restart", "--no-block", TARGET], None)?;
  require_success(started, "starting the Rust compositor desktop")?;

  match idle {
    IdleStartup::Automatic => {
      let started_idle = manager(&["start", "--no-block", IDLE_SERVICE], None)?;
      require_success(started_idle, "starting Console idle for the KMS session")
    }
    IdleStartup::Manual => Ok(()),
  }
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
  let _status =
    LocalSignals::run(child.interrupt_and_wait(Signal::TERM, Duration::from_secs(3)))?;

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn login_exports_only_its_own_local_x_display() -> Result<(), Failure> {
    use console_core_temporary_directories::private;
    use std::ffi::OsStr;
    let directory = LocalTemporaryDirectories::run(private("x11-login"))?;
    let mut runtime = Runtime::create(&directory)?;
    let Ok(mut command) = command_for("session-client");
    command
      .env("DISPLAY", ":99")
      .env("XAUTHORITY", "outer-session");
    runtime.discover_xwayland()?;
    let Ok(()) = runtime.place(&mut command);
    let variable = |cmd: &Command, key: &str| {
      cmd
        .get_envs()
        .find(|(name, _)| *name == OsStr::new(key))
        .and_then(|(_, value)| value.map(OsString::from))
    };
    assert_eq!(variable(&command, "DISPLAY"), None);
    assert_eq!(variable(&command, "XAUTHORITY"), None);
    let record = runtime.display.with_extension("xdisplay");
    LocalFiles::run(console_core_atomic_writes::whole(&record, b"other-host:1"))?;

    match runtime.discover_xwayland() {
      Ok(()) => return Err(Failure::from("accepted remote display")),
      Err(rejected) => assert_eq!(rejected.kind(), io::ErrorKind::Other),
    }

    LocalFiles::run(console_core_atomic_writes::whole(&record, b":42"))?;
    runtime.discover_xwayland()?;
    let Ok(()) = runtime.place(&mut command);
    assert_eq!(variable(&command, "DISPLAY"), Some(OsString::from(":42")));
    assert_eq!(
      variable(&command, "XAUTHORITY"),
      Some(
        runtime
          .display
          .with_extension("xauthority")
          .into_os_string()
      )
    );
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
