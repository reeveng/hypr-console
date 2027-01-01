//! Own the active graphical login and replace its compositor on request.

use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_iteration::{Step, iterate};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs::TryLockError;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use console_compositor::native::{self, GuardedStop, Protection};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_device_locations::LocalPlaces;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use console_core_time::Duration;
use console_operating_system::descriptor_wait::{Conditions, LocalPolling, Wake, WatchSource};
use console_operating_system::files::open_nonblocking_lock_file;
use console_operating_system::program_lifetime::{
  BoundToParent, LocalSignals, Shutdown, alongside,
};
use console_operating_system::unix_stream::{self, LocalSocket};
use console_program_lifetime::{Effect, LocalChildren, capture_output, wait_for_exit};
use console_session::switching_compositor;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
type Failure = Box<dyn std::error::Error>;

const USAGE: &str =
  "session-start --desktop HYPRLAND_CONFIG [--native-kms CARD [--initial-console]]";

use console_compositor::session::switching::{Check, Reply, Strategy, SwitchRequest, Switching};

use console_session_restore::session::configuration::Backend;

fn strategy(backend: Backend) -> Result<Strategy, Never> {
  Ok(match backend {
    Backend::Hyprland => Strategy::QueryProtection,
    Backend::Console => Strategy::GuardedStop,
  })
}

struct Login<'options> {
  hyprland: &'options Path,
  card: Option<&'options Path>,
  initial: Backend,
}

impl<'options> Login<'options> {
  fn read(options: &'options [OsString]) -> Result<Self, Failure> {
    let parsed = parse_options(options);
    let (config, requested_card, initial) = parsed?;

    absolute_login(config, requested_card, initial)
  }

  fn selected(&self, saved: Option<Backend>) -> Result<Backend, Never> {
    Ok(match (self.card, self.initial, saved) {
      (None, _, _) => Backend::Hyprland,
      (Some(_), Backend::Console, _) => Backend::Console,
      (Some(_), Backend::Hyprland, remembered) => remembered.unwrap_or(Backend::Hyprland),
    })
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
    let Ok(record) = native::ControlRecord::beside(&self.path);
    LocalFiles::run(record.read())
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

fn parse_options(
  options: &[OsString],
) -> Result<(&OsString, Option<&OsString>, Backend), Failure> {
  match options {
    [config] => Ok((config, None, Backend::Hyprland)),
    [config, mode, card] => card_option(config, mode, card),
    [config, mode, card, initial] => console_option(config, mode, card, initial),
    _ => Err(Failure::from(USAGE)),
  }
}

fn card_option<'a>(
  config: &'a OsString,
  mode: &'a OsString,
  card: &'a OsString,
) -> Result<(&'a OsString, Option<&'a OsString>, Backend), Failure> {
  match mode.to_str() {
    Some("--native-kms") => Ok((config, Some(card), Backend::Hyprland)),
    Some(_) | None => Err(Failure::from(USAGE)),
  }
}

fn console_option<'a>(
  config: &'a OsString,
  mode: &'a OsString,
  card: &'a OsString,
  initial: &'a OsString,
) -> Result<(&'a OsString, Option<&'a OsString>, Backend), Failure> {
  match (mode.to_str(), initial.to_str()) {
    (Some("--native-kms"), Some("--initial-console")) => {
      Ok((config, Some(card), Backend::Console))
    }
    (Some(_) | None, Some(_) | None) => Err(Failure::from(USAGE)),
  }
}

fn absolute_login<'options>(
  config: &'options OsString,
  requested_card: Option<&'options OsString>,
  initial: Backend,
) -> Result<Login<'options>, Failure> {
  let hyprland = Path::new(config);
  let card = requested_card.map(Path::new);

  match (hyprland.is_absolute(), card.is_none_or(Path::is_absolute)) {
    (true, true) => Ok(Login {
      hyprland,
      card,
      initial,
    }),
    (false, _) | (true, false) => Err(Failure::from(USAGE)),
  }
}

fn sole_card(
  entries: impl IntoIterator<Item = io::Result<OsString>>,
) -> io::Result<Option<PathBuf>> {
  let mut cards = entries
    .into_iter()
    .flat_map(|entry| {
      entry
        .map(|name| {
          let Ok(card) = CardName::from_directory_entry(name);

          card
        })
        .transpose()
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
    Ordering::Equal => absent_default(),
    Ordering::Less | Ordering::Greater => Ok(None),
  }
}

fn absent_default() -> io::Result<Option<PathBuf>> {
  match LocalFiles::run(filesystem::metadata(Path::new("/dev/dri/card0"))) {
    Ok(_) => Ok(None),
    Err(fault) => directory_of(fault),
  }
}

fn directory_of(fault: io::Error) -> io::Result<Option<PathBuf>> {
  match fault.kind().cmp(&io::ErrorKind::NotFound) {
    Ordering::Equal => {
      let entries = LocalFiles::run(filesystem::read_directory(Path::new("/dev/dri")))?;

      sole_card(entries.map(|entry| entry.map(|held| held.file_name())))
    }
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn start(options: &[OsString]) -> impl Effect<(), Failure, LocalPlaces> {
  move |places: &mut LocalPlaces| start_with(options, places)
}

fn read_fallback(card: Option<&Path>) -> Result<Option<PathBuf>, Never> {
  Ok(match fallback_card(card) {
    Ok(found) => found,
    Err(fault) => {
      console_core_logging::warn!("session-start: looking for the display card: {fault}");

      None
    }
  })
}

fn apply_fallback<'a>(login: &mut Login<'a>, card: Option<&'a Path>) -> Result<(), Never> {
  Ok(match card {
    None => {}
    Some(found) => {
      console_core_logging::info!(
        "session-start: using {} because /dev/dri/card0 is absent",
        found.display()
      );
      login.card = Some(found);
    }
  })
}

fn runtime_root(places: &mut LocalPlaces) -> Result<PathBuf, Failure> {
  let Ok(runtime) = console_device_locations::runtime().run(places);
  let root = runtime.ok_or("XDG_RUNTIME_DIR must be an absolute path for the graphical login");

  root.map_err(Failure::from)
}

fn take_lock(lock: &std::fs::File) -> Result<(), Failure> {
  match run_shared(filesystem::try_lock(), lock) {
    Ok(()) => Ok(()),
    Err(TryLockError::WouldBlock) => {
      Err(Failure::from("a Console graphical login is already active"))
    }
    Err(TryLockError::Error(fault)) => Err(Failure::from(fault)),
  }
}

fn pack_command(command: &mut Command) -> Result<(), Failure> {
  let packed =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command);

  match packed {
    Ok(_) => {}
    Err(fault) => {
      console_core_logging::warn!("session-start: packing the browser add-on: {fault}");
    }
  }

  Ok(())
}

fn pack_browser() -> Result<(), Failure> {
  match console_device_internal_programs::LocalInternalPrograms::run(
    console_device_internal_programs::InternalProgram::Web.command(),
  ) {
    Ok(mut command) => pack_command(&mut command),
    Err(fault) => {
      console_core_logging::warn!("session-start: packing the browser add-on: {fault}");

      Ok(())
    }
  }
}

fn wear_and_pack() -> Result<(), Failure> {
  match console_operating_system_palette::wear::here() {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("session-start: wearing the theme: {fault}");
    }
  }

  pack_browser()
}

fn held_boot(login: &Login<'_>, root: &Path) -> Result<(), Failure> {
  let lock = LocalFiles::run(open_nonblocking_lock_file(
    &root.join("console-desktop-login.lock"),
  ))?;
  let locked = take_lock(&lock);

  let () = locked?;

  let Ok(saved) = super::portable::remembered();
  let Ok(initial) = login.selected(saved);
  let worn = wear_and_pack();

  let () = worn?;

  let stop = console_operating_system_signals::stop_pipe()?;
  let mut desktop = Desktop {
    login,
    runtime: root,
    stop: stop.as_fd(),
  };
  let result = boot(initial).run(&mut desktop);
  let cleared = manager(&["unset-environment", switching_compositor::SOCKET]);

  result.and(cleared)
}

fn start_with(options: &[OsString], places: &mut LocalPlaces) -> Result<(), Failure> {
  let mut login = Login::read(options)?;
  let Ok(_reported) = super::migrate_defaults();
  let Ok(fallback) = read_fallback(login.card);

  let Ok(()) = apply_fallback(&mut login, fallback.as_deref());

  let root = runtime_root(places)?;

  held_boot(&login, &root)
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

fn after(
  backend: Backend,
  ended: SessionEnd,
) -> Result<SingleTransition<Session, Launch>, Never> {
  match (backend, ended) {
    (Backend::Hyprland, SessionEnd::Switch) => Session::launch(Launch::Start(Backend::Console)),
    (Backend::Console, SessionEnd::Switch) => Session::launch(Launch::Start(Backend::Hyprland)),
    (_, SessionEnd::Logout) => Session::finish(Ok(())),
    (current, SessionEnd::Exited { status, activation }) => exited(current, status, activation),
    (current, SessionEnd::Unavailable(fault)) => unavailable(current, fault),
  }
}

fn unavailable(
  current: Backend,
  fault: io::Error,
) -> Result<SingleTransition<Session, Launch>, Never> {
  match current {
    Backend::Hyprland => Session::finish(Err(Failure::from(fault))),
    Backend::Console => Session::launch(Launch::RecoverAfterFailure(fault)),
  }
}

fn exited(
  current: Backend,
  status: ExitStatus,
  activation: Activation,
) -> Result<SingleTransition<Session, Launch>, Never> {
  match status.code() {
    Some(0) => Session::finish(Ok(())),
    Some(_) | None => exited_badly(current, status, activation),
  }
}

fn exited_badly(
  current: Backend,
  status: ExitStatus,
  activation: Activation,
) -> Result<SingleTransition<Session, Launch>, Never> {
  match (current, activation) {
    (Backend::Hyprland, _) => {
      Session::finish(Err(Failure::from(format!("Hyprland exited ({status})"))))
    }
    (Backend::Console, Activation::Starting) => Session::launch(Launch::RecoverAfterExit(status)),
    (Backend::Console, Activation::ReadyOrUnknown) => Session::finish(Err(Failure::from(
      format!("the Console compositor exited ({status})"),
    ))),
  }
}

impl Launch {
  fn backend(&self) -> Result<Backend, Never> {
    Ok(match self {
      Self::Start(backend) => *backend,
      Self::RecoverAfterExit(_) | Self::RecoverAfterFailure(_) => Backend::Hyprland,
    })
  }
}

impl Session {
  fn launch(work: Launch) -> Result<SingleTransition<Self, Launch>, Never> {
    let Ok(backend) = work.backend();
    Ok(SingleTransition {
      state: Self::Active(backend),
      effect: Some(work),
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
      Service::Diagnostics,
    ])
  }
}

#[doc = "Owner = the launcher owns the active backend"]
#[doc = "Lifetime = 1 turn per session end"]
#[doc = "Cost = 1 launch per turn"]
#[doc = "Failure = recover a failed console startup"]
#[doc = "Recovery = launch the fallback backend"]
#[doc = "Late events = finished sessions never relaunch"]
#[doc = "Authorize Initialize by launcher -> Start"]
#[doc = "Authorize Exited by backend monitor -> RecoverAfterExit"]
#[doc = "Authorize Logout by session driver -> none"]
#[doc = "Authorize Switch by session driver -> Start"]
#[doc = "Authorize Unavailable by launcher -> RecoverAfterFailure"]
impl SingleEffectMachine for Session {
  type Input = Backend;
  type State = Self;
  type Request = SessionEnd;
  type Effect = Launch;

  fn initialize(
    backend: &Backend,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Launch>, Never> {
    Self::launch(Launch::Start(*backend))
  }

  fn handle(state: Self, ended: SessionEnd) -> Result<SingleTransition<Self, Launch>, Never> {
    match state {
      Self::Finished(result) => Self::finish(result),
      Self::Active(backend) => after(backend, ended),
    }
  }
}

trait DesktopHost {
  fn run_backend(&mut self, backend: Backend) -> Result<SessionEnd, Failure>;
}

struct Desktop<'a> {
  login: &'a Login<'a>,
  runtime: &'a Path,
  stop: BorrowedFd<'a>,
}

impl DesktopHost for Desktop<'_> {
  fn run_backend(&mut self, backend: Backend) -> Result<SessionEnd, Failure> {
    run_backend(self.login, backend, self.runtime, self.stop)
  }
}

#[doc = "One launch owns the backend through cleanup. Only its completed result"]
#[doc = "may select a successor. A cleanup error ends supervision immediately."]
#[must_use]
fn boot<Host: DesktopHost>(initial: Backend) -> impl Effect<(), Failure, Host> {
  move |host: &mut Host| {
    let Ok(first) = Session::initialize(&initial, None);

    iterate((first, host), |(turn, services)| {
      let work = match turn.effect {
        Some(launch) => launch,
        None => return Ok(Step::Halt(finished(turn.state))),
      };

      Ok(match launch(work).run(services) {
        Ok(ended) => {
          let Ok(next) = Session::handle(turn.state, ended);
          Step::Again((next, services))
        }
        Err(fault) => Step::Halt(Err(fault)),
      })
    })?
  }
}

fn finished(state: Session) -> Result<(), Failure> {
  match state {
    Session::Finished(outcome) => outcome,
    Session::Active(_) => Err(Failure::from("missing compositor launch")),
  }
}

#[must_use]
fn launch<Host: DesktopHost>(work: Launch) -> impl Effect<SessionEnd, Failure, Host> {
  move |host: &mut Host| {
    let Ok(backend) = work.backend();

    match work {
      Launch::Start(_) => {}
      Launch::RecoverAfterExit(status) => {
        console_core_logging::warn!(
          "the Console compositor exited ({status}). Starting Hyprland."
        );
      }
      Launch::RecoverAfterFailure(fault) => {
        console_core_logging::warn!("the Console compositor failed: {fault}. Starting Hyprland.");
      }
    }

    host.run_backend(backend)
  }
}

#[doc = "Before spawning, Hyprland can start without the Console card because no Console session is active yet."]
fn bound_switch(
  login: &Login<'_>,
  backend: Backend,
  runtime: &Path,
) -> io::Result<Option<Switch>> {
  let card = match login.card {
    Some(card) => card,
    None => return Ok(None),
  };

  match LocalFiles::run(filesystem::metadata(card)) {
    Ok(_available_card) => {
      let Ok(request) = bound_or_warn(runtime);
      Ok(request)
    }
    Err(fault) => match (backend, fault.kind().cmp(&io::ErrorKind::NotFound)) {
      (Backend::Console, Ordering::Equal) => Err(fault),
      (Backend::Hyprland, _) | (Backend::Console, Ordering::Less | Ordering::Greater) => Ok(None),
    },
  }
}

fn bound_or_warn(runtime: &Path) -> Result<Option<Switch>, Never> {
  Ok(match Switch::bind(runtime) {
    Ok(switch) => Some(switch),
    Err(fault) => {
      console_core_logging::warn!("compositor switching is unavailable: {fault}");

      None
    }
  })
}

fn arm_socket(command: &mut Command, request: Option<&Switch>) -> Result<(), Never> {
  Ok(match request {
    Some(switch) => {
      command.env(switching_compositor::SOCKET, &switch.path);
    }
    None => {
      command.env_remove(switching_compositor::SOCKET);
    }
  })
}

fn stop_backend(backend: Backend, child: &mut BoundToParent) -> Result<(), Failure> {
  match backend {
    Backend::Hyprland => {
      let cleaned = manager(&["stop", console_session::TARGET]);
      let stopped = stop_child(child);

      cleaned.and(stopped)
    }
    Backend::Console => {
      let stopped = stop_child(child);
      let cleaned = manager(&["stop", super::rust_compositor::TARGET]);

      stopped.and(cleaned)
    }
  }
}

fn finish_child(
  backend: Backend,
  stop: BorrowedFd<'_>,
  request: Option<Switch>,
  child: &mut BoundToParent,
) -> Result<SessionEnd, Failure> {
  let outcome = observe(child, stop, backend, request.as_ref());

  drop(request);

  let stopped = stop_backend(backend, child);

  let () = stopped?;

  outcome
}

fn run_backend(
  login: &Login<'_>,
  backend: Backend,
  runtime: &Path,
  stop: BorrowedFd<'_>,
) -> Result<SessionEnd, Failure> {
  let request = match bound_switch(login, backend, runtime) {
    Ok(request) => request,
    Err(fault) => return Ok(SessionEnd::Unavailable(fault)),
  };
  let mut command = login.command(backend)?;

  command.stdin(Stdio::null());
  let Ok(()) = arm_socket(&mut command, request.as_ref());

  match alongside().run(&mut command) {
    Ok(mut child) => finish_child(backend, stop, request, &mut child),
    Err(fault) => Ok(SessionEnd::Unavailable(fault)),
  }
}

enum Heard {
  Again,
  Ended(SessionEnd),
}

fn observe(
  child: &mut BoundToParent,
  stop: BorrowedFd<'_>,
  backend: Backend,
  switch: Option<&Switch>,
) -> Result<SessionEnd, Failure> {
  let exited = LocalSignals::run(child.exit_descriptor())?;
  let signal = WatchSource::from((stop, Conditions::READABLE));
  let exit = WatchSource::from((&exited, Conditions::READABLE));
  let mut watching = vec![signal, exit];

  watching
    .extend(switch.map(|request| WatchSource::from((&request.listener, Conditions::READABLE))));

  iterate((watching, child), |(mut descriptors, process)| {
    let heard = hear(&mut descriptors, switch, backend, process);

    Ok(match heard {
      Ok(Heard::Again) => Step::Again((descriptors, process)),
      Ok(Heard::Ended(ended)) => Step::Halt(Ok(ended)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn hear(
  descriptors: &mut [WatchSource<'_>],
  switch: Option<&Switch>,
  backend: Backend,
  child: &mut BoundToParent,
) -> Result<Heard, Failure> {
  let reason = wait(descriptors)?;

  match (reason, switch) {
    (Ready::Logout, _) => Ok(Heard::Ended(SessionEnd::Logout)),
    (Ready::Switch, Some(mut request)) => {
      let Ok(answer) = switch_answer(backend).run(&mut request);
      Ok(answer)
    }
    (Ready::Switch, None) => Err(Failure::from("an absent switch listener became readable")),
    (Ready::Exited, request) => child_exited(child, backend, request),
  }
}

trait SwitchServices {
  type Endpoint;

  fn accept(&mut self) -> Result<(), Failure>;

  fn lock_unit(&mut self) -> Result<String, Failure>;

  fn protection(&mut self) -> Result<Protection, Failure>;

  fn control_record(&mut self) -> Result<Option<Self::Endpoint>, Failure>;

  fn stop_when_unlocked(&mut self, at: Self::Endpoint) -> Result<GuardedStop, Failure>;
}

impl SwitchServices for &Switch {
  type Endpoint = PathBuf;

  fn accept(&mut self) -> Result<(), Failure> {
    let (connection, _peer) = LocalSocket::run(unix_stream::accept(&self.listener))?;
    drop(connection);
    Ok(())
  }

  fn lock_unit(&mut self) -> Result<String, Failure> {
    let Ok(mut command) = manager_command(&[
      "show",
      "--property=ActiveState",
      "--value",
      "console-lock.service",
    ]);
    checked_stdout(&mut command)
  }

  fn protection(&mut self) -> Result<Protection, Failure> {
    let Ok(mut command) = manager_command(&["show-environment"]);
    let environment = checked_stdout(&mut command)?;
    console_compositor::session::protection(&environment)
      .run(&mut console_device_external_programs::LocalPrograms)
      .map_err(Failure::from)
  }

  fn control_record(&mut self) -> Result<Option<Self::Endpoint>, Failure> {
    self.control().map_err(Failure::from)
  }

  fn stop_when_unlocked(&mut self, at: Self::Endpoint) -> Result<GuardedStop, Failure> {
    native::LocalDatagrams::run(native::stop_when_unlocked(&at)).map_err(Failure::from)
  }
}

#[doc = "At most the lock unit, the control record and the guarded stop."]
#[must_use]
fn switch_answer<Host: SwitchServices>(backend: Backend) -> impl Effect<Heard, Never, Host> {
  move |services: &mut Host| {
    let Ok(strategy) = strategy(backend);
    let answer = match services.accept() {
      Ok(()) => {
        SwitchRequest::<Host::Endpoint>::program(strategy, None, 3, check::<Host>).run(services)
      }
      Err(fault) => {
        console_core_logging::warn!("compositor switch declined: {fault}");
        return Ok(Heard::Again);
      }
    };

    match answer {
      Ok(Switching::Granted) => Ok(Heard::Ended(SessionEnd::Switch)),
      Ok(Switching::Declined) => Ok(Heard::Again),
      Ok(
        incomplete @ (Switching::CheckingSession(_)
        | Switching::FindingControl
        | Switching::CheckingProtection
        | Switching::Stopping),
      )
      | Err(SingleTransition {
        state: incomplete, ..
      }) => {
        console_core_logging::warn!(
          "compositor switch declined: incomplete check in {incomplete:?}"
        );
        Ok(Heard::Again)
      }
    }
  }
}

#[must_use]
fn check<Host: SwitchServices>(
  work: Check<Host::Endpoint>,
) -> impl Effect<Reply<Host::Endpoint>, Never, Host> {
  move |services: &mut Host| {
    let observed = observe_switch(work, services);

    Ok(match observed {
      Ok(reply) => reply,
      Err(fault) => {
        console_core_logging::warn!("compositor switch declined: {fault}");
        Reply::Failed
      }
    })
  }
}

fn observe_switch<Host: SwitchServices>(
  work: Check<Host::Endpoint>,
  services: &mut Host,
) -> Result<Reply<Host::Endpoint>, Failure> {
  match work {
    Check::SessionLock => session_lock(services),
    Check::Protection => services.protection().map(Reply::Protection),
    Check::Control => services.control_record().map(Reply::Control),
    Check::StopWhenUnlocked(at) => services.stop_when_unlocked(at).map(Reply::Stopped),
  }
}

fn session_lock<Host: SwitchServices>(
  services: &mut Host,
) -> Result<Reply<Host::Endpoint>, Failure> {
  let state = services.lock_unit()?;

  Ok(match state.trim() {
    "inactive" => Reply::SessionReady,
    _other => Reply::SessionBlocked,
  })
}

fn child_exited(
  child: &mut BoundToParent,
  backend: Backend,
  mut request: Option<&Switch>,
) -> Result<Heard, Failure> {
  let observed = LocalChildren::run(child.try_wait())?;
  let status = observed.ok_or("the compositor exit descriptor woke before exit")?;
  let Ok(activation) = activation_of(backend).run(&mut request);

  Ok(Heard::Ended(SessionEnd::Exited { status, activation }))
}

#[doc = "Recovery needs evidence that this Console launch never published its address."]
#[must_use]
fn activation_of<Host: SwitchServices>(
  backend: Backend,
) -> impl Effect<Activation, Never, Option<Host>> {
  move |request: &mut Option<Host>| {
    Ok(match (backend, request) {
      (Backend::Console, Some(host)) => match host.control_record() {
        Ok(None) => Activation::Starting,
        Ok(Some(_)) => Activation::ReadyOrUnknown,
        Err(_unreadable_record) => Activation::ReadyOrUnknown,
      },
      (Backend::Hyprland, _) | (Backend::Console, None) => Activation::ReadyOrUnknown,
    })
  }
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

fn ready_event(watching: &[WatchSource<'_>]) -> io::Result<Ready> {
  let mut ready = watching
    .iter()
    .map(|event| event.observed != Conditions::EMPTY);

  match (ready.next(), ready.next(), ready.next()) {
    (Some(true), _, _) => Ok(Ready::Logout),
    (_, Some(true), _) => Ok(Ready::Exited),
    (_, _, Some(true)) => Ok(Ready::Switch),
    (Some(false) | None, _, _) => {
      Err(io::Error::other("no graphical login descriptor was ready"))
    }
  }
}

fn wait(watching: &mut [WatchSource<'_>]) -> io::Result<Ready> {
  iterate(watching, |descriptors| {
    let wake =
      console_operating_system::descriptor_wait::wait(descriptors, None).run(&mut LocalPolling);

    Ok(match wake {
      Ok(Wake::Interrupted) => Step::Again(descriptors),
      Ok(Wake::Ready) => Step::Halt(ready_event(descriptors)),
      Ok(Wake::TimedOut) => {
        Step::Halt(Err(io::Error::other("the graphical login wait timed out")))
      }
      Err(fault) => Step::Halt(Err(fault)),
    })
  })
  .map_err(io::Error::other)?
}

fn stop_child(child: &mut BoundToParent) -> Result<(), Failure> {
  let _status = LocalSignals::run(child.shutdown(Shutdown {
    grace: Duration::from_secs(8),
    reap: Duration::from_secs(3),
  }))?;

  Ok(())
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
  fn normal_login_remembers_the_backend_within_this_machines_capabilities() {
    let mut login = Login {
      hyprland: Path::new("/hyprland.lua"),
      card: Some(Path::new("/dev/dri/card0")),
      initial: Backend::Hyprland,
    };
    assert_eq!(login.selected(None), Ok(Backend::Hyprland));
    assert_eq!(login.selected(Some(Backend::Console)), Ok(Backend::Console));
    login.initial = Backend::Console;
    assert_eq!(
      login.selected(Some(Backend::Hyprland)),
      Ok(Backend::Console)
    );
    login.card = None;
    assert_eq!(
      login.selected(Some(Backend::Console)),
      Ok(Backend::Hyprland)
    );
  }

  #[test]
  fn a_missing_card_allows_recovery_before_the_console_child_starts() -> Result<(), Failure> {
    use console_operating_system_temporary_directories::private;

    let root = LocalTemporaryDirectories::run(private("missing-card"))?;
    let Ok(runtime) = TemporaryPath::directory(root, |_, fault| {
      console_core_logging::warn!("removing test runtime: {fault}")
    });
    let card = runtime.join("card0");
    let login = Login {
      hyprland: Path::new("/hyprland.lua"),
      card: Some(&card),
      initial: Backend::Console,
    };
    let missing = match bound_switch(&login, login.initial, &runtime) {
      Err(fault) => fault,
      Ok(_) => return Err(Failure::from("Console launch accepted a missing DRM card")),
    };
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    let Ok(first) = Session::initialize(&login.initial, None);
    let Ok(recovery) = Session::handle(first.state, SessionEnd::Unavailable(missing));
    assert!(matches!(recovery.state, Session::Active(Backend::Hyprland)));
    assert!(matches!(
      recovery.effect,
      Some(Launch::RecoverAfterFailure(_))
    ));
    let switch = bound_switch(&login, Backend::Hyprland, &runtime)?;
    assert!(switch.is_none());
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
    let Ok(starting) = after(
      Backend::Console,
      SessionEnd::Exited {
        status,
        activation: Activation::Starting,
      },
    );
    let Ok(active) = after(
      Backend::Console,
      SessionEnd::Exited {
        status,
        activation: Activation::ReadyOrUnknown,
      },
    );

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
    let Ok(console) = after(
      Backend::Console,
      SessionEnd::Unavailable(io::Error::from(unavailable)),
    );
    let Ok(hyprland) = after(
      Backend::Hyprland,
      SessionEnd::Unavailable(io::Error::from(unavailable)),
    );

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

#[cfg(test)]
mod switch_tests {
  use super::*;

  struct Host {
    unit: &'static str,
    stop: Result<GuardedStop, native::Error>,
    record: io::Result<Option<u32>>,
    calls: Vec<Check<u32>>,
  }

  impl SwitchServices for Host {
    type Endpoint = u32;

    fn accept(&mut self) -> Result<(), Failure> {
      Ok(())
    }

    fn lock_unit(&mut self) -> Result<String, Failure> {
      self.calls.push(Check::SessionLock);
      Ok(self.unit.to_owned())
    }

    fn protection(&mut self) -> Result<Protection, Failure> {
      self.calls.push(Check::Protection);
      Ok(Protection::Unlocked)
    }

    fn control_record(&mut self) -> Result<Option<Self::Endpoint>, Failure> {
      self.calls.push(Check::Control);
      self
        .record
        .as_ref()
        .copied()
        .map_err(|fault| Failure::from(fault.kind().to_string()))
    }

    fn stop_when_unlocked(&mut self, at: Self::Endpoint) -> Result<GuardedStop, Failure> {
      self.calls.push(Check::StopWhenUnlocked(at));
      self
        .stop
        .as_ref()
        .copied()
        .map_err(|fault| Failure::from(fault.to_string()))
    }
  }

  #[test]
  fn only_confirmed_absence_permits_startup_recovery() {
    let mut request: Option<Host> = None;
    let Ok(unavailable) = activation_of(Backend::Console).run(&mut request);
    assert!(matches!(unavailable, Activation::ReadyOrUnknown));

    for (record, missing) in [
      (Ok(None), true),
      (Ok(Some(42)), false),
      (Err(io::Error::from(io::ErrorKind::PermissionDenied)), false),
    ] {
      request = Some(Host {
        unit: "inactive",
        stop: Err(native::Error::InvalidReply),
        record,
        calls: Vec::new(),
      });
      let Ok(other) = activation_of(Backend::Hyprland).run(&mut request);
      assert!(matches!(other, Activation::ReadyOrUnknown));
      let Ok(console) = activation_of(Backend::Console).run(&mut request);
      assert_eq!(matches!(console, Activation::Starting), missing);
      assert_eq!(
        request.as_ref().map(|host| host.calls.as_slice()),
        Some([Check::Control].as_slice())
      );
    }
  }

  #[test]
  fn a_decline_keeps_the_same_login_available_for_the_next_request() {
    let mut host = Host {
      unit: "activating",
      stop: Err(native::Error::InvalidReply),
      record: Ok(Some(42)),
      calls: Vec::new(),
    };

    for unit in ["active", "activating", "failed", "", "unknown"] {
      host.unit = unit;
      host.calls.clear();
      let request = switch_answer(Backend::Console);
      assert!(host.calls.is_empty());
      let Ok(refused) = request.run(&mut host);
      assert!(matches!(refused, Heard::Again));
      assert_eq!(host.calls, [Check::SessionLock]);
    }

    host.unit = "inactive\n";
    let checks = [
      Check::SessionLock,
      Check::Control,
      Check::StopWhenUnlocked(42),
    ];
    host.calls.clear();
    let Ok(failed) = switch_answer(Backend::Console).run(&mut host);
    assert!(matches!(failed, Heard::Again));
    assert_eq!(host.calls, checks);

    host.calls.clear();
    host.stop = Ok(GuardedStop::Accepted);
    let Ok(granted) = switch_answer(Backend::Console).run(&mut host);
    assert!(matches!(granted, Heard::Ended(SessionEnd::Switch)));
    assert_eq!(host.calls, checks);

    host.calls.clear();
    let Ok(returning) = switch_answer(Backend::Hyprland).run(&mut host);
    assert!(matches!(returning, Heard::Ended(SessionEnd::Switch)));
    assert_eq!(host.calls, [Check::SessionLock, Check::Protection]);
  }
}

#[cfg(test)]
mod supervision_tests {
  use super::*;
  use std::collections::VecDeque;

  #[derive(Default)]
  struct Supervisor {
    launches: Vec<Backend>,
    replies: VecDeque<Result<SessionEnd, Failure>>,
  }

  impl DesktopHost for Supervisor {
    fn run_backend(&mut self, backend: Backend) -> Result<SessionEnd, Failure> {
      self.launches.push(backend);

      match self.replies.pop_front() {
        Some(reply) => reply,
        None => Err(Failure::from("unexpected compositor launch")),
      }
    }
  }

  #[test]
  fn switching_and_recovery_follow_the_last_completed_launch() -> Result<(), Failure> {
    let mut host = Supervisor::default();
    host.replies.extend([
      Ok(SessionEnd::Switch),
      Ok(SessionEnd::Unavailable(io::Error::from(
        io::ErrorKind::NotFound,
      ))),
      Ok(SessionEnd::Switch),
      Ok(SessionEnd::Logout),
    ]);
    let login = boot(Backend::Hyprland);
    assert!(host.launches.is_empty());
    login.run(&mut host)?;
    assert_eq!(
      host.launches,
      [
        Backend::Hyprland,
        Backend::Console,
        Backend::Hyprland,
        Backend::Console
      ]
    );
    assert!(host.replies.is_empty());
    Ok(())
  }

  #[test]
  fn failed_cleanup_never_starts_another_backend() {
    let mut host = Supervisor::default();
    host.replies.push_back(Err(Failure::from("cleanup failed")));
    let result = boot(Backend::Console).run(&mut host);
    assert!(result.is_err_and(|fault| fault.to_string() == "cleanup failed"));
    assert_eq!(host.launches, [Backend::Console]);
  }
}
