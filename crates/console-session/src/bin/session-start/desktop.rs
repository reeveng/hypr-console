//! Own the active graphical login and replace its compositor on request.

use std::ffi::OsString;
use std::fs::TryLockError;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_core_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_core_external_programs::Program;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_places::LocalPlaces;
use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_core_time::Duration;
use console_operating_system_linux::descriptor_wait::{LocalPolling, PollFd, PollFlags, Wake};
use console_operating_system_linux::files::open_nonblocking_lock_file;
use console_operating_system_process_supervision_local::{
  BoundToParent, LocalSignals, LocalStopControls, StopSocket, alongside,
};
use console_program_lifetime::{Effect, LocalChildren, wait_for_exit};
use console_session::switching_compositor;
use console_signals::Signal;
use console_waiting::clock::LiveClock;

type Failure = Box<dyn std::error::Error>;

const USAGE: &str =
  "session-start --desktop HYPRLAND_CONFIG [--native-kms CARD [--initial-console]]";

#[derive(Clone, Copy)]
enum Backend {
  Hyprland,
  Console,
}

struct Login<'options> {
  hyprland: &'options Path,
  card: Option<&'options Path>,
  initial: Backend,
}

impl<'options> Login<'options> {
  fn read(options: &'options [OsString]) -> Result<Self, Failure> {
    let (config, requested_card, initial) = match options {
      [config] => (config, None, Backend::Hyprland),
      [config, mode, card] => match mode.to_str() {
        Some("--native-kms") => (config, Some(card), Backend::Hyprland),
        Some(_) | None => return Err(Failure::from(USAGE)),
      },
      [config, mode, card, initial] => match (mode.to_str(), initial.to_str()) {
        (Some("--native-kms"), Some("--initial-console")) => {
          (config, Some(card), Backend::Console)
        }
        (Some(_) | None, Some(_) | None) => return Err(Failure::from(USAGE)),
      },
      _ => return Err(Failure::from(USAGE)),
    };
    let hyprland = Path::new(config);
    let card = requested_card.map(Path::new);

    match (hyprland.is_absolute(), card.is_none_or(Path::is_absolute)) {
      (true, true) => Ok(Self {
        hyprland,
        card,
        initial,
      }),
      _ => Err(Failure::from(USAGE)),
    }
  }

  fn command(&self, backend: Backend) -> Result<Command, Failure> {
    match backend {
      Backend::Hyprland => {
        let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Compositor.command());
        command
          .arg("start")
          .arg(self.hyprland)
          .env("XDG_CURRENT_DESKTOP", "Hyprland")
          .env("XDG_SESSION_TYPE", "wayland")
          .env("XDG_SESSION_DESKTOP", "console");
        Ok(command)
      }
      Backend::Console => {
        let card = self.card.ok_or("the Console compositor needs a DRM card")?;
        let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::SessionStart.command());
        let Ok(program) = LocalInternalPrograms::run(InternalProgram::CompositorService.at());
        let Ok(recovery) = LocalInternalPrograms::run(InternalProgram::LockScreen.at());
        command
          .arg("--compositor")
          .arg(program)
          .arg("--lock-recovery")
          .arg(recovery)
          .arg("--native-kms")
          .arg(card);
        Ok(command)
      }
    }
  }
}

struct Runtime(PathBuf);

impl Drop for Runtime {
  fn drop(&mut self) {
    match LocalFiles::run(filesystem::remove_folder_tree(&self.0)) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("removing graphical login directory: {fault}"),
    }
  }
}

struct Switch {
  listener: StopSocket,
  path: PathBuf,
  _directory: Runtime,
}

impl Switch {
  fn bind(root: &Path) -> Result<Self, Failure> {
    let location = LocalTemporaryDirectories::run(private_under(root, "s"))?;
    let directory = Runtime(location);
    let path = directory.0.join("s");
    let listener = LocalStopControls::run(StopSocket::bind(&path))?;

    Ok(Self {
      listener,
      path,
      _directory: directory,
    })
  }
}

pub(super) fn start(options: &[OsString]) -> Result<(), Failure> {
  let login = Login::read(options)?;
  let Ok(runtime) = LocalPlaces::run(console_core_places::runtime());
  let root = runtime.ok_or("XDG_RUNTIME_DIR must be an absolute path for the graphical login")?;
  let lock = LocalFiles::run(open_nonblocking_lock_file(
    &root.join("console-desktop-login.lock"),
  ))?;

  match run_shared(filesystem::try_lock(), &lock) {
    Ok(()) => {}
    Err(TryLockError::WouldBlock) => {
      return Err(Failure::from("a Console graphical login is already active"));
    }
    Err(TryLockError::Error(fault)) => return Err(Failure::from(fault)),
  }

  let stop = console_signals::stop_pipe()?;
  let result = supervise(&login, &root, stop.as_fd());
  let cleared = manager(&["unset-environment", switching_compositor::SOCKET]);

  result.and(cleared)
}

enum SessionEnd {
  Switch,
  Logout,
  Exited(ExitStatus),
  Unavailable(io::Error),
}

enum Next {
  Start(Backend),
  RecoverAfterExit(ExitStatus),
  RecoverAfterFailure(io::Error),
  Finish(Result<(), Failure>),
}

impl Backend {
  fn after(self, ended: SessionEnd) -> Result<Next, console_core_never::Never> {
    Ok(match (self, ended) {
      (Self::Hyprland, SessionEnd::Switch) => Next::Start(Self::Console),
      (Self::Console, SessionEnd::Switch) => Next::Start(Self::Hyprland),
      (_, SessionEnd::Logout) => Next::Finish(Ok(())),
      (current, SessionEnd::Exited(status)) => match status.code() {
        Some(0) => Next::Finish(Ok(())),
        Some(_) | None => match current {
          Self::Hyprland => {
            Next::Finish(Err(Failure::from(format!("Hyprland exited ({status})"))))
          }
          Self::Console => Next::RecoverAfterExit(status),
        },
      },
      (Self::Hyprland, SessionEnd::Unavailable(fault)) => Next::Finish(Err(Failure::from(fault))),
      (Self::Console, SessionEnd::Unavailable(fault)) => Next::RecoverAfterFailure(fault),
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "each compositor waits for an explicit switch, logout signal, or child exit"
  )
)]
fn supervise(login: &Login<'_>, runtime: &Path, stop: BorrowedFd<'_>) -> Result<(), Failure> {
  let mut backend = login.initial;

  loop {
    let result = run_backend(login, backend, runtime, stop)?;
    let Ok(next) = backend.after(result);
    backend = match next {
      Next::Start(requested) => requested,
      Next::RecoverAfterExit(status) => {
        console_core_logging::warn!(
          "the Console compositor exited ({status}). Starting Hyprland."
        );
        Backend::Hyprland
      }
      Next::RecoverAfterFailure(fault) => {
        console_core_logging::warn!("the Console compositor failed: {fault}. Starting Hyprland.");
        Backend::Hyprland
      }
      Next::Finish(outcome) => return outcome,
    };
  }
}

fn run_backend(
  login: &Login<'_>,
  backend: Backend,
  runtime: &Path,
  stop: BorrowedFd<'_>,
) -> Result<SessionEnd, Failure> {
  let request = match login.card.map(filesystem::metadata) {
    Some(probe) => match LocalFiles::run(probe) {
      Ok(_available_card) => match Switch::bind(runtime) {
        Ok(switch) => Some(switch),
        Err(fault) => {
          console_core_logging::warn!("compositor switching is unavailable: {fault}");
          None
        }
      },
      Err(_unavailable_card) => None,
    },
    None => None,
  };
  let mut command = login.command(backend)?;
  command.stdin(Stdio::null());

  match &request {
    Some(switch) => {
      command.env(switching_compositor::SOCKET, &switch.path);
    }
    None => {
      command.env_remove(switching_compositor::SOCKET);
    }
  }

  let mut child = match alongside().run(&mut command) {
    Ok(child) => child,
    Err(fault) => return Ok(SessionEnd::Unavailable(fault)),
  };
  let outcome = observe(
    &mut child,
    stop,
    request.as_ref().map(|switch| &switch.listener),
  );
  drop(request);

  match backend {
    Backend::Hyprland => {
      let cleaned = manager(&["stop", console_session::TARGET]);
      let stopped = stop_child(&mut child);
      cleaned.and(stopped)?;
    }
    Backend::Console => {
      let stopped = stop_child(&mut child);
      let cleaned = manager(&["stop", super::rust_compositor::TARGET]);
      stopped.and(cleaned)?;
    }
  }

  outcome
}

fn observe(
  child: &mut BoundToParent,
  stop: BorrowedFd<'_>,
  switch: Option<&StopSocket>,
) -> Result<SessionEnd, Failure> {
  let exited = LocalSignals::run(child.exit_descriptor())?;
  let signal = PollFd::from_borrowed_fd(stop, PollFlags::IN);
  let exit = PollFd::new(&exited, PollFlags::IN);
  let mut watching = vec![signal, exit];
  watching.extend(switch.map(|socket| PollFd::new(socket, PollFlags::IN)));
  let reason = wait(&mut watching)?;

  match reason {
    Ready::Logout => Ok(SessionEnd::Logout),
    Ready::Switch => Ok(SessionEnd::Switch),
    Ready::Exited => {
      let observed = LocalChildren::run(child.try_wait())?;
      let status = observed.ok_or("the compositor exit descriptor woke before exit")?;

      Ok(SessionEnd::Exited(status))
    }
  }
}

enum Ready {
  Logout,
  Exited,
  Switch,
}

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "continue polling the login descriptors after an interrupted wait"
  )
)]
fn wait(watching: &mut [PollFd<'_>]) -> io::Result<Ready> {
  loop {
    let wake = console_operating_system_linux::descriptor_wait::wait(watching, None)
      .run(&mut LocalPolling)?;

    match wake {
      Wake::Interrupted => continue,
      Wake::TimedOut => return Err(io::Error::other("the graphical login wait timed out")),
      Wake::Ready => {}
    }

    let mut ready = watching.iter().map(|event| !event.revents().is_empty());
    return match (ready.next(), ready.next(), ready.next()) {
      (Some(true), _, _) => Ok(Ready::Logout),
      (_, Some(true), _) => Ok(Ready::Exited),
      (_, _, Some(true)) => Ok(Ready::Switch),
      _ => Err(io::Error::other("no graphical login descriptor was ready")),
    };
  }
}

fn stop_child(child: &mut BoundToParent) -> Result<(), Failure> {
  match LocalSignals::run(child.interrupt_and_wait(Signal::TERM, Duration::from_secs(8))) {
    Ok(_status) => Ok(()),
    Err(fault) => {
      console_core_logging::warn!("stopping the graphical login: {fault}");
      let _status = LiveClock::run(child.terminate_within(Duration::from_secs(3)))?;
      Ok(())
    }
  }
}

fn manager(arguments: &[&str]) -> Result<(), Failure> {
  let Ok(mut command) = Program::Systemctl.command();
  command.arg("--user").args(arguments);
  let status = wait_for_exit().run(&mut command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Failure::from(format!(
      "systemctl --user {} returned {status}",
      arguments.join(" ")
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unavailable_console_falls_back_but_an_unavailable_hyprland_ends_the_login()
  -> Result<(), console_core_never::Never> {
    let unavailable = io::ErrorKind::NotFound;
    let Ok(console) =
      Backend::Console.after(SessionEnd::Unavailable(io::Error::from(unavailable)));
    let Ok(hyprland) =
      Backend::Hyprland.after(SessionEnd::Unavailable(io::Error::from(unavailable)));

    assert!(matches!(console, Next::RecoverAfterFailure(fault) if fault.kind() == unavailable));
    assert!(matches!(
      hyprland,
      Next::Finish(Err(fault))
        if fault.downcast_ref::<io::Error>().is_some_and(|error| error.kind() == unavailable)
    ));

    Ok(())
  }
}
