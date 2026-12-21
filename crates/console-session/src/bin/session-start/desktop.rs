//! Own the active graphical login and replace its compositor on request.

use console_core_atomic_writes::filesystem::TemporaryPath;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs::TryLockError;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_compositor::native::{self, Protection};
use console_core_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_core_external_programs::Program;
use console_core_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_places::LocalPlaces;
use console_core_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_core_time::Duration;
use console_operating_system_linux::descriptor_wait::{LocalPolling, PollFd, PollFlags, Wake};
use console_operating_system_linux::files::open_nonblocking_lock_file;
use console_operating_system_linux::unix_stream::{self, LocalSocket};
use console_operating_system_process_supervision_local::{
  BoundToParent, LocalSignals, alongside,
};
use console_program_lifetime::{Effect, LocalChildren, capture_output, wait_for_exit};
use console_session::switching_compositor;
use console_signals::Signal;
use console_waiting::clock::LiveClock;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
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

struct Switch {
  listener: UnixListener,
  path: PathBuf,
  _directory: TemporaryPath,
}

impl Switch {
  fn bind(root: &Path) -> Result<Self, Failure> {
    let location = LocalTemporaryDirectories::run(private_under(root, "s"))?;
    let Ok(directory) = TemporaryPath::directory(location, |_, fault| {
      console_core_logging::warn!("removing graphical login directory: {fault}")
    });
    let path = directory.join("s");
    let listener = LocalSocket::run(unix_stream::bind(&path))?;
    LocalSocket::run(unix_stream::listener_mode(
      &listener,
      unix_stream::Mode::Nonblocking,
    ))?;

    Ok(Self {
      listener,
      path,
      _directory: directory,
    })
  }

  fn control(&self) -> io::Result<Option<PathBuf>> {
    let at = self
      .path
      .with_extension(switching_compositor::CONTROL_RECORD);

    match LocalFiles::run(console_core_atomic_writes::read_bounded_text(&at, 512)) {
      Ok(control) => {
        let control_path = PathBuf::from(control);
        let absolute = control_path
          .is_absolute()
          .then_some(control_path)
          .ok_or_else(|| io::Error::other("the Console compositor control path is relative"))?;

        Ok(Some(absolute))
      }
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        Ordering::Equal => Ok(None),
        Ordering::Less | Ordering::Greater => Err(fault),
      },
    }
  }
}

struct CardName(OsString);

impl CardName {
  fn from_directory_entry(name: OsString) -> Result<Option<Self>, console_core_never::Never> {
    let digits = match name.to_str().and_then(|text| text.strip_prefix("card")) {
      Some(number) => number,
      None => return Ok(None),
    };

    Ok(
      match (digits, digits.bytes().find(|byte| !byte.is_ascii_digit())) {
        ("", _) | (_, Some(_)) => None,
        (_, None) => Some(Self(name)),
      },
    )
  }
}

impl AsRef<Path> for CardName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn sole_card(
  entries: impl IntoIterator<Item = io::Result<OsString>>,
) -> io::Result<Option<PathBuf>> {
  let mut cards = entries
    .into_iter()
    .filter_map(|entry| match entry {
      Ok(name) => {
        let Ok(card) = CardName::from_directory_entry(name);

        card.map(Ok)
      }
      Err(fault) => Some(Err(fault)),
    })
    .fuse();
  let first = cards.next().transpose()?;
  let second = cards.next().transpose()?;

  Ok(match (first, second) {
    (Some(only), None) => Some(Path::new("/dev/dri").join(only)),
    (Some(_), Some(_)) | (None, _) => None,
  })
}

fn fallback_card(requested: Option<&Path>) -> io::Result<Option<PathBuf>> {
  let default = Path::new("/dev/dri/card0");

  match requested.cmp(&Some(default)) {
    Ordering::Equal => {}
    Ordering::Less | Ordering::Greater => return Ok(None),
  }

  let directory = match LocalFiles::run(filesystem::metadata(default)) {
    Ok(_) => return Ok(None),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Path::new("/dev/dri"),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };

  let entries = LocalFiles::run(filesystem::read_directory(directory))?;

  sole_card(entries.map(|entry| entry.map(|held| held.file_name())))
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn start(options: &[OsString]) -> impl Effect<(), Failure, LocalPlaces> {
  move |places: &mut LocalPlaces| start_with(options, places)
}

fn start_with(options: &[OsString], places: &mut LocalPlaces) -> Result<(), Failure> {
  let mut login = Login::read(options)?;
  let fallback = match fallback_card(login.card) {
    Ok(card) => card,
    Err(fault) => {
      console_core_logging::warn!("session-start: looking for the display card: {fault}");
      None
    }
  };

  match fallback.as_deref() {
    None => {}
    Some(card) => {
      console_core_logging::info!(
        "session-start: using {} because /dev/dri/card0 is absent",
        card.display()
      );
      login.card = Some(card);
    }
  }

  let Ok(runtime) = console_core_places::runtime().run(places);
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
  let result = boot(&login, &root, stop.as_fd());
  let cleared = manager(&["unset-environment", switching_compositor::SOCKET]);

  result.and(cleared)
}

enum SessionEnd {
  Switch,
  Logout,
  Exited {
    status: ExitStatus,
    activation: Activation,
  },
  Unavailable(io::Error),
}

enum Activation {
  Starting,
  ReadyOrUnknown,
}

enum Session {
  Active(Backend),
  Finished(Result<(), Failure>),
}

enum Launch {
  Start(Backend),
  RecoverAfterExit(ExitStatus),
  RecoverAfterFailure(io::Error),
}

impl Backend {
  fn after(self, ended: SessionEnd) -> Result<SingleTransition<Session, Launch>, Never> {
    match (self, ended) {
      (Self::Hyprland, SessionEnd::Switch) => Session::start(Self::Console),
      (Self::Console, SessionEnd::Switch) => Session::start(Self::Hyprland),
      (_, SessionEnd::Logout) => Session::finish(Ok(())),
      (current, SessionEnd::Exited { status, activation }) => match status.code() {
        Some(0) => Session::finish(Ok(())),
        Some(_) | None => match (current, activation) {
          (Self::Hyprland, _) => {
            Session::finish(Err(Failure::from(format!("Hyprland exited ({status})"))))
          }
          (Self::Console, Activation::Starting) => {
            Session::recover(Launch::RecoverAfterExit(status))
          }
          (Self::Console, Activation::ReadyOrUnknown) => Session::finish(Err(Failure::from(
            format!("the Console compositor exited ({status})"),
          ))),
        },
      },
      (Self::Hyprland, SessionEnd::Unavailable(fault)) => {
        Session::finish(Err(Failure::from(fault)))
      }
      (Self::Console, SessionEnd::Unavailable(fault)) => {
        Session::recover(Launch::RecoverAfterFailure(fault))
      }
    }
  }
}

impl Session {
  fn start(backend: Backend) -> Result<SingleTransition<Self, Launch>, Never> {
    Ok(SingleTransition {
      state: Self::Active(backend),
      effect: Some(Launch::Start(backend)),
    })
  }

  fn recover(reason: Launch) -> Result<SingleTransition<Self, Launch>, Never> {
    Ok(SingleTransition {
      state: Self::Active(Backend::Hyprland),
      effect: Some(reason),
    })
  }

  fn finish(result: Result<(), Failure>) -> Result<SingleTransition<Self, Launch>, Never> {
    Ok(SingleTransition {
      state: Self::Finished(result),
      effect: None,
    })
  }
}

impl EffectDependencies for Launch {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[
      Service::Session,
      Service::Process,
      Service::Compositor,
      Service::FileSystem,
      Service::Clock,
    ])
  }
}

impl SingleEffectMachine for Session {
  type Input = Backend;
  type State = Self;
  type Request = SessionEnd;
  type Effect = Launch;

  fn initialize(
    backend: &Backend,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Launch>, Never> {
    Self::start(*backend)
  }

  fn handle(state: Self, ended: SessionEnd) -> Result<SingleTransition<Self, Launch>, Never> {
    match state {
      Self::Finished(result) => Self::finish(result),
      Self::Active(backend) => backend.after(ended),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "each turn waits for logout, a compositor switch, or a child exit"
  )
)]
fn boot(login: &Login<'_>, runtime: &Path, stop: BorrowedFd<'_>) -> Result<(), Failure> {
  let Ok(mut turn) = Session::initialize(&login.initial, None);

  loop {
    let backend = match turn.effect {
      Some(Launch::Start(backend)) => backend,
      Some(Launch::RecoverAfterExit(status)) => {
        console_core_logging::warn!(
          "the Console compositor exited ({status}). Starting Hyprland."
        );
        Backend::Hyprland
      }
      Some(Launch::RecoverAfterFailure(fault)) => {
        console_core_logging::warn!("the Console compositor failed: {fault}. Starting Hyprland.");
        Backend::Hyprland
      }
      None => {
        return match turn.state {
          Session::Finished(outcome) => outcome,
          Session::Active(_) => Err(Failure::from("missing compositor launch")),
        };
      }
    };
    let result = run_backend(login, backend, runtime, stop)?;
    let Ok(next) = Session::handle(turn.state, result);
    turn = next;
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
  let outcome = observe(&mut child, stop, backend, request.as_ref());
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

#[cfg_attr(
  dylint_lib = "explicit054_no_loop",
  expect(
    explicit054_no_loop,
    reason = "a refused switch leaves the supervisor listening for the next login event"
  )
)]
fn observe(
  child: &mut BoundToParent,
  stop: BorrowedFd<'_>,
  backend: Backend,
  switch: Option<&Switch>,
) -> Result<SessionEnd, Failure> {
  let exited = LocalSignals::run(child.exit_descriptor())?;
  let signal = PollFd::from_borrowed_fd(stop, PollFlags::IN);
  let exit = PollFd::new(&exited, PollFlags::IN);
  let mut watching = vec![signal, exit];
  watching.extend(switch.map(|request| PollFd::new(&request.listener, PollFlags::IN)));

  loop {
    let reason = wait(&mut watching)?;

    match (reason, switch) {
      (Ready::Logout, _) => return Ok(SessionEnd::Logout),
      (Ready::Switch, Some(request)) => match approve_switch(backend, request) {
        Ok(Permission::Granted) => return Ok(SessionEnd::Switch),
        Ok(Permission::Declined) => {}
        Err(fault) => console_core_logging::warn!("compositor switch declined: {fault}"),
      },
      (Ready::Switch, None) => {
        return Err(Failure::from("an absent switch listener became readable"));
      }
      (Ready::Exited, request) => {
        let observed = LocalChildren::run(child.try_wait())?;
        let status = observed.ok_or("the compositor exit descriptor woke before exit")?;
        let activation = match (backend, request.map(Switch::control)) {
          (Backend::Console, Some(Ok(None))) => Activation::Starting,
          _ => Activation::ReadyOrUnknown,
        };

        return Ok(SessionEnd::Exited { status, activation });
      }
    }
  }
}

enum Permission {
  Granted,
  Declined,
}

fn approve_switch(backend: Backend, request: &Switch) -> Result<Permission, Failure> {
  let (connection, _peer) = LocalSocket::run(unix_stream::accept(&request.listener))?;
  drop(connection);

  let Ok(mut command) = manager_command(&[
    "show",
    "--property=ActiveState",
    "--value",
    "console-lock.service",
  ]);
  let lock = checked_stdout(&mut command)?;

  match lock.trim() {
    "inactive" => {}
    _ => return Ok(Permission::Declined),
  }

  match backend {
    Backend::Hyprland => hyprland_unlocked(),
    Backend::Console => {
      let control = request.control()?;
      let at = match control {
        Some(at) => at,
        None => return Ok(Permission::Declined),
      };
      let state =
        console_compositor::native::LocalDatagrams::run(native::stop_when_unlocked(&at))?;

      Ok(match state {
        Protection::Unlocked => Permission::Granted,
        Protection::Securing | Protection::Locked => Permission::Declined,
      })
    }
  }
}

fn hyprland_unlocked() -> Result<Permission, Failure> {
  let Ok(mut command) = manager_command(&["show-environment"]);
  let environment = checked_stdout(&mut command)?;
  let instance = environment.lines().find_map(|line| {
    let (name, value) = line.split_once('=')?;

    (name == console_compositor::session::SIGNATURE && !value.is_empty()).then_some(value)
  });
  let signature = instance.ok_or("the user manager has no Hyprland instance")?;
  let Ok(mut control) = console_compositor::session::control();
  let state = checked_stdout(control.args(["-i", signature, "locked"]))?;

  Ok(match state.trim() {
    "false" => Permission::Granted,
    _ => Permission::Declined,
  })
}

fn checked_stdout(command: &mut Command) -> Result<String, Failure> {
  let response = capture_output().run(command)?;

  match response.status.code() {
    Some(0) => {
      let output = String::from_utf8(response.stdout)?;

      Ok(output)
    }
    Some(_) | None => Err(Failure::from(format!(
      "checking session protection returned {}",
      response.status
    ))),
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
  let Ok(mut command) = manager_command(arguments);
  let status = wait_for_exit().run(&mut command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(Failure::from(format!(
      "systemctl --user {} returned {status}",
      arguments.join(" ")
    ))),
  }
}

fn manager_command(arguments: &[&str]) -> Result<Command, console_core_never::Never> {
  let Ok(mut command) = Program::Systemctl.command();
  command.arg("--user").args(arguments);

  Ok(command)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_an_unambiguous_display_card_can_replace_the_missing_default() -> Result<(), Failure> {
    let choose = |names: &[&str]| sole_card(names.iter().map(|name| Ok(OsString::from(name))));

    let only = choose(&["by-path", "renderD128", "card1"])?;
    let ambiguous = choose(&["card1", "card2"])?;
    let unrelated = choose(&[
      "card",
      "card1-DP-1",
      "renderD128",
      "/card1",
      "card1/../card2",
    ])?;
    let unspecified = fallback_card(None)?;
    let specified = fallback_card(Some(Path::new("/dev/dri/card3")))?;

    assert_eq!(only, Some(PathBuf::from("/dev/dri/card1")));
    assert_eq!(ambiguous, None);
    assert_eq!(unrelated, None);
    assert_eq!(unspecified, None);
    assert_eq!(specified, None);

    Ok(())
  }

  #[test]
  fn switching_then_logging_out_stops_launches() {
    let Ok(first) = Session::initialize(&Backend::Hyprland, None);
    let Ok(second) = Session::handle(first.state, SessionEnd::Switch);
    assert!(matches!(
      second.effect,
      Some(Launch::Start(Backend::Console))
    ));
    let Ok(done) = Session::handle(second.state, SessionEnd::Logout);
    assert!(matches!(done.state, Session::Finished(Ok(()))));
    assert!(done.effect.is_none());
  }

  #[test]
  fn an_active_console_failure_ends_the_login() -> Result<(), Failure> {
    let Ok(mut command) = Program::Sh.command();
    let status = wait_for_exit().run(command.args(["-c", "exit 1"]))?;
    let Ok(starting) = Backend::Console.after(SessionEnd::Exited {
      status,
      activation: Activation::Starting,
    });
    let Ok(active) = Backend::Console.after(SessionEnd::Exited {
      status,
      activation: Activation::ReadyOrUnknown,
    });

    assert!(matches!(starting.effect,Some(Launch::RecoverAfterExit(exited)) if exited==status));
    assert!(matches!(
      active.state,
      Session::Finished(Err(fault)) if fault.to_string().contains("the Console compositor exited")
    ));

    Ok(())
  }

  #[test]
  fn an_unavailable_console_falls_back_but_an_unavailable_hyprland_ends_the_login()
  -> Result<(), console_core_never::Never> {
    let unavailable = io::ErrorKind::NotFound;
    let Ok(console) =
      Backend::Console.after(SessionEnd::Unavailable(io::Error::from(unavailable)));
    let Ok(hyprland) =
      Backend::Hyprland.after(SessionEnd::Unavailable(io::Error::from(unavailable)));

    assert!(
      matches!(console.effect,Some(Launch::RecoverAfterFailure(fault)) if fault.kind()==unavailable)
    );
    assert!(matches!(
      hyprland.state,
      Session::Finished(Err(fault))
        if fault.downcast_ref::<io::Error>().is_some_and(|error| error.kind() == unavailable)
    ));

    Ok(())
  }
}
