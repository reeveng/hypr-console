//! Own the active graphical login and replace its compositor on request.

use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_iteration::{Step, iterate};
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
use console_operating_system::descriptor_wait::{LocalPolling, WatchSource, Conditions, Wake};
use console_operating_system::files::open_nonblocking_lock_file;
use console_operating_system::unix_stream::{self, LocalSocket};
use console_operating_system::program_lifetime::{
  BoundToParent, LocalSignals, Shutdown, alongside,
};
use console_program_lifetime::{Effect, LocalChildren, capture_output, wait_for_exit};
use console_session::switching_compositor;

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
    let parsed = parse_options(options);
    let (config, requested_card, initial) = parsed?;

    absolute_login(config, requested_card, initial)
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
  let Ok(runtime) = console_core_places::runtime().run(places);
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
  let packed = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    command,
  );

  match packed {
    Ok(_) => {}
    Err(fault) => {
      console_core_logging::warn!("session-start: packing the browser add-on: {fault}");
    }
  }

  Ok(())
}

fn pack_browser() -> Result<(), Failure> {
  match console_core_internal_programs::LocalInternalPrograms::run(
    console_core_internal_programs::InternalProgram::Web.command(),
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

  let worn = wear_and_pack();

  let () = worn?;

  let stop = console_signals::stop_pipe()?;
  let result = boot(login, root, stop.as_fd());
  let cleared = manager(&["unset-environment", switching_compositor::SOCKET]);

  result.and(cleared)
}

fn start_with(options: &[OsString], places: &mut LocalPlaces) -> Result<(), Failure> {
  let mut login = Login::read(options)?;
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

impl Backend {
  fn after(self, ended: SessionEnd) -> Result<SingleTransition<Session, Launch>, Never> {
    match (self, ended) {
      (Self::Hyprland, SessionEnd::Switch) => Session::start(Self::Console),
      (Self::Console, SessionEnd::Switch) => Session::start(Self::Hyprland),
      (_, SessionEnd::Logout) => Session::finish(Ok(())),
      (current, SessionEnd::Exited { status, activation }) => exited(current, status, activation),
      (current, SessionEnd::Unavailable(fault)) => unavailable(current, fault),
    }
  }
}

fn unavailable(
  current: Backend,
  fault: io::Error,
) -> Result<SingleTransition<Session, Launch>, Never> {
  match current {
    Backend::Hyprland => Session::finish(Err(Failure::from(fault))),
    Backend::Console => Session::recover(Launch::RecoverAfterFailure(fault)),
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
    (Backend::Console, Activation::Starting) => Session::recover(Launch::RecoverAfterExit(status)),
    (Backend::Console, Activation::ReadyOrUnknown) => Session::finish(Err(Failure::from(
      format!("the Console compositor exited ({status})"),
    ))),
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

enum Booted {
  Again,
  Done(Result<(), Failure>),
}

fn boot(login: &Login<'_>, runtime: &Path, stop: BorrowedFd<'_>) -> Result<(), Failure> {
  let Ok(turn) = Session::initialize(&login.initial, None);

  iterate(turn, |mut current| {
    Ok(match step(&mut current, login, runtime, stop) {
      Ok(Booted::Again) => Step::Again(current),
      Ok(Booted::Done(outcome)) => Step::Halt(outcome),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn step(
  turn: &mut SingleTransition<Session, Launch>,
  login: &Login<'_>,
  runtime: &Path,
  stop: BorrowedFd<'_>,
) -> Result<Booted, Failure> {
  match turn.effect.take() {
    Some(launch) => launched(turn, login, runtime, stop, launch),
    None => {
      let state = std::mem::replace(&mut turn.state, Session::Finished(Ok(())));

      Ok(Booted::Done(finished(state)))
    }
  }
}

fn finished(state: Session) -> Result<(), Failure> {
  match state {
    Session::Finished(outcome) => outcome,
    Session::Active(_) => Err(Failure::from("missing compositor launch")),
  }
}

fn launched(
  turn: &mut SingleTransition<Session, Launch>,
  login: &Login<'_>,
  runtime: &Path,
  stop: BorrowedFd<'_>,
  launch: Launch,
) -> Result<Booted, Failure> {
  let backend = match launch {
    Launch::Start(backend) => backend,
    Launch::RecoverAfterExit(status) => {
      console_core_logging::warn!(
        "the Console compositor exited ({status}). Starting Hyprland."
      );

      Backend::Hyprland
    }
    Launch::RecoverAfterFailure(fault) => {
      console_core_logging::warn!("the Console compositor failed: {fault}. Starting Hyprland.");

      Backend::Hyprland
    }
  };
  let result = run_backend(login, backend, runtime, stop)?;
  let state = std::mem::replace(&mut turn.state, Session::Finished(Ok(())));
  let Ok(next) = Session::handle(state, result);

  *turn = next;

  Ok(Booted::Again)
}

fn bound_switch(login: &Login<'_>, runtime: &Path) -> Result<Option<Switch>, Never> {
  match login.card.map(filesystem::metadata) {
    Some(probe) => match LocalFiles::run(probe) {
      Ok(_available_card) => bound_or_warn(runtime),
      Err(_unavailable_card) => Ok(None),
    },
    None => Ok(None),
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
  let Ok(request) = bound_switch(login, runtime);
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
    let heard = match wait(&mut descriptors) {
      Ok(reason) => react(reason, switch, backend, process),
      Err(fault) => Err(Failure::from(fault)),
    };

    Ok(match heard {
      Ok(Heard::Again) => Step::Again((descriptors, process)),
      Ok(Heard::Ended(ended)) => Step::Halt(Ok(ended)),
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

fn react(
  reason: Ready,
  switch: Option<&Switch>,
  backend: Backend,
  child: &mut BoundToParent,
) -> Result<Heard, Failure> {
  match (reason, switch) {
    (Ready::Logout, _) => Ok(Heard::Ended(SessionEnd::Logout)),
    (Ready::Switch, Some(request)) => switch_answer(backend, request),
    (Ready::Switch, None) => Err(Failure::from("an absent switch listener became readable")),
    (Ready::Exited, request) => child_exited(child, backend, request),
  }
}

fn switch_answer(backend: Backend, request: &Switch) -> Result<Heard, Failure> {
  match approve_switch(backend, request) {
    Ok(Permission::Granted) => Ok(Heard::Ended(SessionEnd::Switch)),
    Ok(Permission::Declined) => Ok(Heard::Again),
    Err(fault) => {
      console_core_logging::warn!("compositor switch declined: {fault}");

      Ok(Heard::Again)
    }
  }
}

fn child_exited(
  child: &mut BoundToParent,
  backend: Backend,
  request: Option<&Switch>,
) -> Result<Heard, Failure> {
  let observed = LocalChildren::run(child.try_wait())?;
  let status = observed.ok_or("the compositor exit descriptor woke before exit")?;
  let Ok(activation) = activation_of(backend, request);

  Ok(Heard::Ended(SessionEnd::Exited { status, activation }))
}

fn activation_of(backend: Backend, request: Option<&Switch>) -> Result<Activation, Never> {
  Ok(match (backend, request.map(Switch::control)) {
    (Backend::Console, Some(Ok(None))) => Activation::Starting,
    (Backend::Hyprland, _) | (Backend::Console, _) => Activation::ReadyOrUnknown,
  })
}

enum Permission {
  Granted,
  Declined,
}

enum LockState {
  Inactive,
  Active,
}

fn approve_switch(backend: Backend, request: &Switch) -> Result<Permission, Failure> {
  let (connection, _peer) = LocalSocket::run(unix_stream::accept(&request.listener))?;

  drop(connection);

  let inactive = lock_inactive()?;

  match inactive {
    LockState::Inactive => backend_unlocked(backend, request),
    LockState::Active => Ok(Permission::Declined),
  }
}

fn lock_inactive() -> Result<LockState, Failure> {
  let Ok(mut command) = manager_command(&[
    "show",
    "--property=ActiveState",
    "--value",
    "console-lock.service",
  ]);
  let lock = checked_stdout(&mut command)?;

  Ok(match lock.trim() {
    "inactive" => LockState::Inactive,
    _ => LockState::Active,
  })
}

fn backend_unlocked(backend: Backend, request: &Switch) -> Result<Permission, Failure> {
  match backend {
    Backend::Hyprland => hyprland_unlocked(),
    Backend::Console => console_unlocked(request),
  }
}

fn console_unlocked(request: &Switch) -> Result<Permission, Failure> {
  let control = request.control()?;

  match control {
    Some(at) => protection_at(&at),
    None => Ok(Permission::Declined),
  }
}

fn protection_at(at: &Path) -> Result<Permission, Failure> {
  let state = console_compositor::native::LocalDatagrams::run(native::stop_when_unlocked(at))?;

  Ok(match state {
    Protection::Unlocked => Permission::Granted,
    Protection::Securing | Protection::Locked => Permission::Declined,
  })
}

fn hyprland_unlocked() -> Result<Permission, Failure> {
  let Ok(mut command) = manager_command(&["show-environment"]);
  let environment = checked_stdout(&mut command)?;
  let instance = environment
    .lines()
    .flat_map(|line| line.split_once('='))
    .find(|(name, value)| *name == console_compositor::session::SIGNATURE && !value.is_empty())
    .map(|(_, value)| value);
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

fn ready_event(watching: &[WatchSource<'_>]) -> io::Result<Ready> {
  let mut ready = watching
    .iter()
    .map(|event| event.observed != Conditions::EMPTY);

  match (ready.next(), ready.next(), ready.next()) {
    (Some(true), _, _) => Ok(Ready::Logout),
    (_, Some(true), _) => Ok(Ready::Exited),
    (_, _, Some(true)) => Ok(Ready::Switch),
    (Some(false) | None, _, _) => Err(io::Error::other("no graphical login descriptor was ready")),
  }
}

fn wait(watching: &mut [WatchSource<'_>]) -> io::Result<Ready> {
  iterate(watching, |descriptors| {
    let wake = console_operating_system::descriptor_wait::wait(descriptors, None)
      .run(&mut LocalPolling);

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
