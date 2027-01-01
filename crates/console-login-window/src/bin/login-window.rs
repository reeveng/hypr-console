//! The half of the login window that touches the machine: the console, PAM,
//! the greeter and the desktop, in a loop that ends only when something could
//! not be stood up -- which is systemd's to answer, by the unit's `OnFailure=`.
//!
//! With `--autologin` a desktop that ends well is logged straight back into,
//! whichever session the autologin file names by then. That is how Game Mode is
//! crossed to and back: `steamos-session-select` writes the other session's name
//! and ends this one, and the display manager is what starts the next. Only a
//! desktop that fell is met with the greeter, because a session that crashes
//! and is started again at once is a loop nobody can press their way out of.
//!
//! The greeter asks for a pattern, and a person who never chose one has none
//! to give. So with no pattern kept, a login that is asked for goes straight
//! through, and a desktop that fell ends this program instead: systemd starts
//! it again, and three consecutive startup failures reach the recovery menu, a way
//! out that asks nobody for anything.
//!
//! **No session is opened by the login window itself.** PAM's session step
//! puts whoever calls it into the session it opens -- pam_systemd moves the
//! calling process into the session's scope -- and a login window that opened
//! the greeter's session in its own process was, from then on, inside the
//! greeter's session. The person's session opened after it was refused by
//! pam_systemd as a session inside a session, quietly, because the line is
//! `optional`: no runtime directory, and the compositor threw on its first
//! line, inside the greeter's scope, as the person. So each session is opened
//! by a worker, this same program started again with `--session`, which opens
//! it, starts the one program the session is for, waits, closes it and ends.
//! That is greetd's shape and lightdm's, and it is why they have one.
//!
//! The console a desktop is started on is opened again for each desktop, not
//! kept from the start. A session on the terminal ending leaves every handle to
//! it hung up, and a hung-up handle answers every request with EIO, so the
//! first desktop after the greeter could not make tty1 its controlling
//! terminal. logind meets the same thing restoring a VT, and does the same:
//! a fresh handle. Only its input is the console, which is what makes it the
//! controlling terminal; what it prints goes where this prints, the journal,
//! because a compositor's log written to tty1 is a screen of it on the device
//! before the first frame covers it.
//!
//! The login worker and its PAM session both run until logout. A command
//! deadline on either process would tear down a healthy desktop.
//! Only the login window signals systemd. The greeter reports its first
//! frame and the desktop worker reports successful launch over stdout.
//! The desktop itself sends output to the journal.
//!
//! The login window sends only parsed colors to the greeter worker. The greeter
//! keeps its own HOME and needs no access to the desktop account's files.
//!
//! PAM may omit LANG. Keep the system language in that case so shells can
//! measure a Unicode prompt in columns and redraw input in the right place.

use console_device_external_programs::ExternalCommand as _;
use console_core_iteration::reject::*;
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, ExitCode, Stdio};

use console_core_arguments::{Flag, Operands, Presence, Reason, Takes, ValidationError, read};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_login_session::{
  Credentials, LoginError, Request, Rules, Session, Transaction, trusted,
};
use console_login_window::fingerprint::{self, Verifier};
use console_login_window::password;
use console_login_window::protocol::{
  Buffered, FromGreeter, REQUEST_BYTES, Reader, ToGreeter, from_greeter, line_to_greeter,
};
use console_login_window::sessions::{self, SESSIONS};
use console_login_window::stored_pattern::{self, Hash, PatternAttempts, PatternStoreError};
use console_login_window::system::{self, LocalLoginResources, Person, Terminal};
use console_login_window::way_in::{Autologin, Before, Ended, FELL, THEME, WayIn, way_in};
use console_operating_system::descriptor_wait::{self, LocalPolling, Polling, Wake};
use console_operating_system::program_lifetime::{BoundToParent, LocalSignals, alongside};
use console_operating_system_descriptors::{Conditions, WatchSource, wait_sources};
use console_program_lifetime::LocalChildren;
use console_operating_system::systemd::readiness::LocalServiceManager;
use console_session::{LoginBackend, PlasmaLogin};

const CONSOLE: &str = "/dev/tty1";

const NUMBER: u32 = 1;

const LOGIN: &str = "console-login";

const GREETING: &str = "console-greeter";

const GREETER: &str = "console-greeter";
const GREETER_THEME: &str = "CONSOLE_GREETER_THEME";

const PERSON: [&str; 1] = ["PERSON"];

const AUTOLOGIN: Flag = Flag {
  spelling: "--autologin",
  takes: Takes::None,
  about: "let PERSON in once, at boot, without the greeter",
};

const SESSION: Flag = Flag {
  spelling: "--session",
  takes: Takes::Value("KIND"),
  about: "be PERSON's greeter or PERSON's desktop, which is how this starts itself",
};

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "login-window",
  about: "the login on the first console: the greeter, then PERSON's desktop, and the greeter again when it ends",
  flags: &[AUTOLOGIN, SESSION, FELL],
  operands: Operands::Named(&PERSON),
};

const GREETER_SESSION: &str = "greeter";

const DESKTOP_SESSION: &str = "desktop";

const TERMINAL: &str = "getty@tty1.service";

console_core_failures::failure! {
  enum LoginWindowError {
    Nobody(name: String) => "{name} is not an account on this machine",
    Account(name: String, why: io::Error) => "cannot look {name} up: {why}",
    Console(why: io::Error) => "cannot hold {CONSOLE}: {why}",
    Session(why: LoginError) => "{why}",
    Starting(why: io::Error) => "cannot start: {why}",
    GreeterLeft => "the greeter went away without anybody logging in",
    NoDesktop(named: String) => "{named} names no command to run",
    Pattern(why: PatternStoreError) => "{why}",
    FellWithNoPattern =>
      "the desktop fell, and with no pattern kept there is nothing for the greeter to ask",
    Fell => "what this session started ended badly",
  }
}

enum Choice {
  LoggedIn,
  Terminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Worker {
  Greeter(Before),
  Desktop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Arguments {
  Window(String, Autologin),
  Worker(Worker, String),
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let worker = words
    .split_first()
    .map(|(flag, arguments)| (flag.as_str(), arguments));
  let Ok(account) = LocalPlaces::run(console_device_locations::login_name());
  let login_name = account.as_deref().and_then(OsStr::to_str);

  match worker {
    Some((password::WORKER, [service])) => {
      let input = match io::stdin().as_fd().try_clone_to_owned() {
        Ok(input) => input,
        Err(fault) => {
          console_core_logging::debug!("could not open password input: {fault}");
          return ExitCode::FAILURE;
        }
      };
      let Ok(status) = password::work(
        service,
        login_name,
        input,
        &console_operating_system_waiting::clock::SystemMonotonicClock,
      )
      .provide((
        console_operating_system_processes::pipe::LocalPipes,
        console_login_window::LocalAuthenticationFiles,
        console_login_session::LocalPam,
      ))
      .run(&mut ());
      return status;
    }
    Some((fingerprint::WORKER, [operation, person])) => {
      static JOURNAL: console_core_logging::LogDestination =
        console_core_logging::LogDestination {
          minimum: console_core_logging::Severity::Debug,
          write: |record| eprintln!("{}", record.message),
        };
      let _installed =
        console_core_logging::LocalLogging::run(console_core_logging::install(&JOURNAL));
      let Ok(now) =
        console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
      let request = fingerprint::WorkerRequest {
        operation,
        person,
        login_name,
      };
      let Ok(status) = fingerprint::work(request, now)
        .provide((fingerprint::LocalBus, console_login_session::LocalPam))
        .run(&mut ());
      return status;
    }
    Some(_) | None => {}
  }

  let Ok(code) = console_core_arguments::run_main(&COMMAND, &words, asked, |asked| {
    let Ok(ran) = run(asked);

    ran
  });

  code
}

fn asked(words: &[String]) -> Result<Arguments, ValidationError> {
  let read = read(&COMMAND, words);
  let line = read?;
  let operands = line.exactly(PERSON);
  let [name] = operands?;
  let Ok(session) = line.value(SESSION);
  let Ok(autologin) = line.presence(AUTOLOGIN);
  let Ok(fell) = line.presence(FELL);

  let decided = match session {
    None => asked_window(name, autologin, fell),
    Some(kind) => asked_worker((name, kind), autologin, fell),
  };

  asked_with_decided(&line, decided)
}

fn asked_worker(
  (name, kind): (&str, &str),
  autologin: Presence,
  fell: Presence,
) -> Result<Arguments, Reason> {
  let worker = match (autologin, kind, fell) {
    (Presence::Present, _, _) => {
      return Err(Reason::ExtraArgument(AUTOLOGIN.spelling.to_owned()));
    }
    (Presence::Absent, GREETER_SESSION, _) => {
      let Ok(before) = greeter_start(fell);
      Worker::Greeter(before)
    }
    (Presence::Absent, DESKTOP_SESSION, Presence::Absent) => Worker::Desktop,
    (Presence::Absent, DESKTOP_SESSION, Presence::Present) => {
      return Err(Reason::ExtraArgument(FELL.spelling.to_owned()));
    }
    (Presence::Absent, other, _) => {
      return Err(Reason::InvalidValue {
        of: SESSION.spelling,
        value: other.to_owned(),
      });
    }
  };

  Ok(Arguments::Worker(worker, name.to_owned()))
}

fn greeter_start(fell: Presence) -> Result<Before, Never> {
  Ok(match fell {
    Presence::Absent => Before::Boot,
    Presence::Present => Before::Desktop(Ended::Fell),
  })
}

fn asked_window(
  name: &String,
  autologin: Presence,
  fell: Presence,
) -> core::result::Result<Arguments, Reason> {
  match (autologin, fell) {
    (Presence::Present, Presence::Absent) => Ok(Arguments::Window(name.clone(), Autologin::Yes)),
    (Presence::Absent, Presence::Absent) => Ok(Arguments::Window(name.clone(), Autologin::No)),
    (Presence::Present | Presence::Absent, Presence::Present) => {
      Err(Reason::ExtraArgument(FELL.spelling.to_string()))
    }
  }
}

fn asked_with_decided(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  decided: core::result::Result<Arguments, Reason>,
) -> Result<Arguments, ValidationError> {
  match decided {
    Ok(asked) => Ok(asked),
    Err(reason) => {
      let Ok(refusal) = line.refusal(reason);

      Err(refusal)
    }
  }
}

fn run(asked: Arguments) -> Result<Result<(), LoginWindowError>, Never> {
  Ok(match asked {
    Arguments::Worker(worker, name) => worked(worker, &name),
    Arguments::Window(name, autologin) => looped(&name, autologin),
  })
}

fn looped(name: &str, autologin: Autologin) -> Result<(), LoginWindowError> {
  let looked = looked_up(name);
  let person = looked?;
  let looked_2 = looked_up(GREETER);
  let greeter = looked_2?;
  let opened = LocalLoginResources::run(system::console(Path::new(CONSOLE)));
  let console = opened.map_err(LoginWindowError::Console)?;
  let shown = LocalLoginResources::run(system::shown(&console, NUMBER));

  shown.map_err(LoginWindowError::Console)?;

  looped_with_greeter(autologin, &person, &greeter)
}

fn looped_with_greeter(
  autologin: Autologin,
  person: &Person,
  greeter: &Person,
) -> Result<(), LoginWindowError> {
  let turned = iterate(Before::Boot, |before| {
    Ok(
      match turn(
        Turn {
          person: person,
          greeter: greeter,
          autologin,
        },
        before,
      ) {
        Ok(Step::Again(before_2)) => Step::Again(before_2),
        Ok(Step::Halt(())) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      },
    )
  });

  match turned {
    Ok(turned_2) => turned_2,
    Err(Endless) => Ok(()),
  }
}

#[derive(Clone, Copy)]
struct Turn<'a> {
  person: &'a Person,
  greeter: &'a Person,
  autologin: Autologin,
}

fn turn(around: Turn<'_>, before: Before) -> Result<Step<Before, ()>, LoginWindowError> {
  let Turn {
    person,
    greeter,
    autologin,
  } = around;
  let looked = console_operating_system_atomic_writes::LocalFiles::run(stored_pattern::stored(&person.home));
  let stored = looked.map_err(LoginWindowError::Pattern)?;
  let Ok(way) = way_in(autologin, before, stored);
  let choice = match way {
    WayIn::LetIn => Choice::LoggedIn,
    WayIn::Greet(hash) => {
      let greeted = greeted(greeter, person, before, &hash);

      greeted?
    }
    WayIn::Refuse => return Err(LoginWindowError::FellWithNoPattern),
  };

  turn_with_person(person, choice)
}

fn turn_with_person(
  person: &Person,
  choice: Choice,
) -> Result<Step<Before, ()>, LoginWindowError> {
  match choice {
    Choice::LoggedIn => {
      let ran = desktop(person);
      let now = ran?;

      Ok(Step::Again(Before::Desktop(now)))
    }
    Choice::Terminal => {
      let Ok(mut starting) = console_device_external_programs::Program::Systemctl.command();

      let started = console_program_lifetime::Effect::run(
        console_program_lifetime::wait_for_exit(),
        starting.args(["--no-block", "start", TERMINAL]),
      );

      started.map_err(LoginWindowError::Starting)?;

      Ok(Step::Halt(()))
    }
  }
}

fn worker(kind: Worker, person: &Person) -> Result<Command, Never> {
  let Ok(mut starting) = LocalInternalPrograms::run(InternalProgram::LoginWindow.command());
  let Ok(words) = worker_words(kind, &person.name);

  starting.args(words);

  Ok(starting)
}

fn worker_words(kind: Worker, name: &str) -> Result<Vec<String>, Never> {
  let said: &[&str] = match kind {
    Worker::Greeter(Before::Desktop(Ended::Fell)) => {
      &[SESSION.spelling, GREETER_SESSION, name, FELL.spelling]
    }
    Worker::Greeter(Before::Boot | Before::Desktop(Ended::Well)) => {
      &[SESSION.spelling, GREETER_SESSION, name]
    }
    Worker::Desktop => &[SESSION.spelling, DESKTOP_SESSION, name],
  };

  Ok(said.iter().map(|word| (*word).to_string()).collect())
}

fn worked(kind: Worker, name: &str) -> Result<(), LoginWindowError> {
  let ran = worked_ran(kind, name)?;
  let ended = ran?;

  match ended {
    Ended::Well => Ok(()),
    Ended::Fell => Err(LoginWindowError::Fell),
  }
}

fn worked_ran(
  kind: Worker,
  name: &str,
) -> Result<core::result::Result<Ended, LoginWindowError>, LoginWindowError> {
  let looked = looked_up(name);
  let person = looked?;
  Ok(match kind {
    Worker::Greeter(before) => greeter_session(&person, before),
    Worker::Desktop => desktop_session(&person, &mut PlasmaLogin),
  })
}

fn looked_up(name: &str) -> Result<Person, LoginWindowError> {
  match LocalLoginResources::run(system::person(name)) {
    Ok(Some(person)) => Ok(person),
    Ok(None) => Err(LoginWindowError::Nobody(name.to_string())),
    Err(why) => Err(LoginWindowError::Account(name.to_string(), why)),
  }
}

fn environment(person: &Person, class: &str) -> Result<Vec<(String, String)>, Never> {
  let home = person.home.display().to_string();
  let shell = person.shell.display().to_string();

  Ok(vec![
    ("XDG_SEAT".to_string(), "seat0".to_string()),
    ("XDG_SESSION_CLASS".to_string(), class.to_string()),
    ("XDG_SESSION_TYPE".to_string(), "wayland".to_string()),
    ("XDG_VTNR".to_string(), NUMBER.to_string()),
    ("USER".to_string(), person.name.clone()),
    ("LOGNAME".to_string(), person.name.clone()),
    ("HOME".to_string(), home),
    ("SHELL".to_string(), shell),
    ("TERM".to_string(), "linux".to_string()),
  ])
}

fn opened(
  transaction: Transaction,
  person: &Person,
  class: &str,
  credentials: Credentials,
) -> Result<Session, LoginWindowError> {
  let Ok(wanted) = environment(person, class);
  let pairs: Vec<(&str, &str)> = wanted
    .iter()
    .map(|(name, value)| (name.as_str(), value.as_str()))
    .collect();
  let terminal = format!("tty{NUMBER}");
  let session = console_login_session::LocalPam::run(transaction.open_session(
    &terminal,
    &pairs,
    credentials,
  ));

  session.map_err(LoginWindowError::Session)
}

fn prepared(command: &mut Command, session: &Session, person: &Person) -> Result<(), Never> {
  let Ok(pairs) = console_login_session::LocalPam::run(session.environment());
  let Ok(language) = LocalPlaces.variable_text("LANG");
  let Ok(()) = session_environment(command, language.as_deref(), pairs);
  command.current_dir(&person.home);

  Ok(())
}

fn session_environment(
  command: &mut Command,
  language: Option<&str>,
  pairs: Vec<OsString>,
) -> Result<(), Never> {
  let default_language = match language {
    None | Some("" | "C" | "POSIX") => "C.UTF-8",
    Some(configured) => configured,
  };
  command.env_clear().env("LANG", default_language);

  for pair in pairs.into_iter().reject(|pair| pair == "LANG=") {
    let mut parts = pair.as_bytes().splitn(2, |byte| *byte == b'=');

    match (parts.next(), parts.next()) {
      (Some(name), Some(value)) => {
        command.env(OsStr::from_bytes(name), OsStr::from_bytes(value));
      }
      (None, _) | (_, None) => {}
    }
  }

  Ok(())
}

fn desktop(person: &Person) -> Result<Ended, LoginWindowError> {
  let Ok(mut starting) = worker(Worker::Desktop, person);
  starting.stdout(Stdio::piped());
  run_session(&mut starting, &mut LocalPolling, announce_startup)
}

const STARTED: [u8; 1] = [1];

fn announce_startup(worker: &mut BoundToParent) -> io::Result<()> {
  use console_operating_system_processes::pipe::{LocalPipes, TimedReadPipe};
  use std::os::fd::OwnedFd;
  const STARTUP_TIMEOUT: console_core_time::Duration = console_core_time::Duration::from_secs(30);

  let Ok(pipe) = worker.take_stdout();
  let output = pipe.ok_or_else(|| io::Error::other("missing session startup pipe"))?;
  let reader = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(output)))?;
  let mut message = [0];
  let length = LocalPipes::run(reader.read_some(&mut message, STARTUP_TIMEOUT))?;
  session_started(length, message)?;
  LocalServiceManager::run(console_operating_system::systemd::readiness::ready())
}

fn session_started(length: u32, message: [u8; 1]) -> io::Result<()> {
  match (length, message) {
    (1, STARTED) => Ok(()),
    (0, _) => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
    (1.., _) => Err(io::Error::other("invalid session startup message")),
  }
}

fn run_session(
  starting: &mut Command,
  polling: &mut impl Polling,
  started: impl FnOnce(&mut BoundToParent) -> io::Result<()>,
) -> Result<Ended, LoginWindowError> {
  let began = console_operating_system::Effect::run(alongside(), starting);
  let mut running = began.map_err(LoginWindowError::Starting)?;
  let descriptor = LocalSignals::run(running.exit_descriptor());
  let exited = descriptor.map_err(LoginWindowError::Starting)?;
  started(&mut running).map_err(LoginWindowError::Starting)?;
  wait_for_session(&exited, polling)?;
  session_end(&mut running)
}

fn wait_for_session(
  exited: &impl std::os::fd::AsFd,
  polling: &mut impl Polling,
) -> Result<(), LoginWindowError> {
  let mut watched = [WatchSource::from((exited, Conditions::READABLE))];
  let waited = iterate((&mut watched, polling), |(watching, service)| {
    let wake =
      console_operating_system::Effect::run(descriptor_wait::wait(watching, None), service);
    Ok(match wake {
      Ok(Wake::Interrupted | Wake::TimedOut) => Step::Again((watching, service)),
      Ok(Wake::Ready) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  });
  let ready = waited.map_err(|why| LoginWindowError::Starting(io::Error::other(why)))?;
  ready.map_err(LoginWindowError::Starting)
}

fn session_end(running: &mut BoundToParent) -> Result<Ended, LoginWindowError> {
  let observed = LocalChildren::run(running.try_wait()).map_err(LoginWindowError::Starting)?;
  let status = observed.ok_or_else(|| {
    LoginWindowError::Starting(io::Error::other(
      "session exit descriptor signalled before exit",
    ))
  })?;

  Ok(match status.code() {
    Some(0) => Ended::Well,
    Some(_) | None => Ended::Fell,
  })
}

struct SessionEntry<'a>(&'a OsStr);

impl<'a> SessionEntry<'a> {
  fn from_name(name: &'a str) -> Result<Self, LoginWindowError> {
    let entry = OsStr::new(name);

    match Path::new(entry).file_name().reject(|file| *file != entry) {
      Some(component) => Ok(Self(component)),
      None => Err(LoginWindowError::NoDesktop(name.to_owned())),
    }
  }
}

impl AsRef<Path> for SessionEntry<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

fn desktop_session(
  person: &Person,
  backend: &mut impl LoginBackend,
) -> Result<Ended, LoginWindowError> {
  let Ok(named) = console_session::Effect::run(console_session::next_entry(), backend);
  let command = desktop_command(&named)?;
  let (program, rest) = command
    .split_first()
    .ok_or(LoginWindowError::NoDesktop(named))?;

  let session = open_desktop(person)?;
  let Ok(mut starting) = console_device_external_programs::command_for(program);
  let Ok(()) = prepared(&mut starting, &session, person);
  let _console = wire_desktop(&mut starting)?;
  starting.args(rest);

  LocalLoginResources::run(system::started_as(
    &mut starting,
    person,
    Terminal::Controlling,
  ))
  .map_err(LoginWindowError::Starting)?;
  let ended = run_session(&mut starting, &mut LocalPolling, |_| report_started());
  drop(session);

  ended
}

fn report_started() -> io::Result<()> {
  let mut pipe = io::stdout().lock();
  pipe.write_all(&STARTED)?;
  pipe.flush()
}

fn wire_desktop(starting: &mut Command) -> Result<File, LoginWindowError> {
  let opened = LocalLoginResources::run(system::console(Path::new(CONSOLE)));
  let console = opened.map_err(LoginWindowError::Console)?;

  wired(starting, &console)?;
  Ok(console)
}

fn desktop_command(named: &str) -> Result<Vec<String>, LoginWindowError> {
  let file = SessionEntry::from_name(named)?;
  let path = Path::new(SESSIONS).join(file);
  let entry = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&path),
  ) {
    Ok(entry) => entry,
    Err(why) => {
      return Err(LoginWindowError::NoDesktop(format!(
        "{}: {why}",
        path.display()
      )));
    }
  };
  let Ok(command) = sessions::command(&entry);
  command.ok_or_else(|| LoginWindowError::NoDesktop(named.to_owned()))
}

fn open_desktop(person: &Person) -> Result<Session, LoginWindowError> {
  let request = Request {
    service: LOGIN,
    person: &person.name,
    rules: Rules::System,
  };
  let begun = console_login_session::LocalPam::run(trusted(request));
  let transaction = begun.map_err(LoginWindowError::Session)?;
  opened(transaction, person, "user", Credentials::Establish)
}

fn wired(command: &mut Command, console: &File) -> Result<(), LoginWindowError> {
  let input = console.try_clone().map_err(LoginWindowError::Console)?;
  let journal = io::stderr()
    .as_fd()
    .try_clone_to_owned()
    .map_err(LoginWindowError::Console)?;
  let output = journal.try_clone().map_err(LoginWindowError::Console)?;

  command
    .stdin(Stdio::from(input))
    .stdout(Stdio::from(output))
    .stderr(Stdio::from(journal));

  Ok(())
}

fn greeter_options(
  starting: &mut Command,
  before: Before,
  theme: Option<String>,
) -> Result<(), Never> {
  match theme {
    Some(settings) => {
      starting.arg(THEME.spelling).arg(settings);
    }
    None => {}
  }

  match before {
    Before::Desktop(Ended::Fell) => {
      starting.arg(FELL.spelling);
    }
    Before::Boot | Before::Desktop(Ended::Well) => {}
  }

  Ok(())
}

fn greeter_session(greeter: &Person, before: Before) -> Result<Ended, LoginWindowError> {
  let request = Request {
    service: GREETING,
    person: &greeter.name,
    rules: Rules::System,
  };
  let begun = console_login_session::LocalPam::run(trusted(request));
  let transaction = begun.map_err(LoginWindowError::Session)?;
  let opened = opened(transaction, greeter, "greeter", Credentials::Without);
  let session = opened?;
  let Ok(mut starting) = LocalInternalPrograms::run(InternalProgram::LoginGreeter.command());
  let Ok(()) = prepared(&mut starting, &session, greeter);
  let Ok(theme) = LocalPlaces.variable_text(GREETER_THEME);
  let Ok(()) = greeter_options(&mut starting, before, theme);

  LocalLoginResources::run(system::started_as(&mut starting, greeter, Terminal::None))
    .map_err(LoginWindowError::Starting)?;
  let ended = run_session(&mut starting, &mut LocalPolling, |_| Ok(()));
  drop(session);

  ended
}

fn greeted(
  greeter: &Person,
  person: &Person,
  before: Before,
  hash: &Hash,
) -> Result<Choice, LoginWindowError> {
  let Ok(mut starting) = worker(Worker::Greeter(before), greeter);
  let Ok(settings) = console_operating_system_palette::wear::settings_in(&person.home);
  let Ok(theme) = settings.serialize();
  starting.env(GREETER_THEME, theme);

  starting.stdin(Stdio::piped()).stdout(Stdio::piped());

  let began = console_operating_system::Effect::run(alongside(), &mut starting);
  let mut running = began.map_err(LoginWindowError::Starting)?;
  let mut conversation = conversation_with(&mut running, person)?;
  let Ok(ended) = greeted_iterate(hash, &mut conversation);
  let choice = match ended {
    Ok(outcome) => outcome?,
    Err(Endless) => return Err(LoginWindowError::GreeterLeft),
  };

  drop(conversation.fingerprint);

  greeted_with_running(&mut running, choice)
}

fn conversation_with(
  running: &mut BoundToParent,
  person: &Person,
) -> Result<Conversation, LoginWindowError> {
  let Ok(reading) = running.take_stdout();
  let Ok(writing) = running.take_stdin();
  let (pipe, output) = match (reading, writing) {
    (Some(from_greeter), Some(to_greeter)) => (from_greeter, to_greeter),
    (None, _) | (Some(_), None) => return Err(LoginWindowError::GreeterLeft),
  };
  let Ok(fingerprint) = Verifier::new(&person.name).run(&mut LocalLoginResources);
  let input = Reader::new(pipe, REQUEST_BYTES).map_err(LoginWindowError::Starting)?;
  Ok(Conversation {
    input,
    output,
    fingerprint,
    patterns: PatternAttempts::default(),
  })
}

fn greeted_iterate(
  hash: &Hash,
  conversation: &mut Conversation,
) -> core::result::Result<
  core::result::Result<core::result::Result<Choice, LoginWindowError>, Endless>,
  Never,
> {
  Ok(iterate(conversation, |current| {
    Ok(
      match current.heard(hash, || {
        let Ok(clock_reading) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
        clock_reading
      }) {
        Ok(Step::Again(())) => Step::Again(current),
        Ok(Step::Halt(choice)) => Step::Halt(Ok(choice)),
        Err(fault) => Step::Halt(Err(fault)),
      },
    )
  }))
}

fn greeted_with_running(
  running: &mut BoundToParent,
  choice: Choice,
) -> Result<Choice, LoginWindowError> {
  match choice {
    Choice::LoggedIn => {
      let _greeter_exit = console_operating_system_waiting::clock::LiveClock::run(running.wait())
        .inspect_err(|why| eprintln!("login-window: cannot wait for the greeter: {why}"));
    }
    Choice::Terminal => {}
  }

  Ok(choice)
}

struct Conversation {
  input: Reader<ChildStdout>,
  output: ChildStdin,
  fingerprint: Verifier,
  patterns: PatternAttempts,
}

impl Conversation {
  fn heard(
    &mut self,
    hash: &Hash,
    clock: impl Fn() -> console_operating_system_waiting::clock::Instant,
  ) -> Result<Step<(), Choice>, LoginWindowError> {
    let ready = listening(&self.input, &self.fingerprint).map_err(LoginWindowError::Starting)?;

    match ready {
      Ready::Greeter => self.read_request(hash, clock),
      Ready::Fingerprint => {
        let Ok(event) = Verifier::response().run(&mut self.fingerprint);
        self.respond(event.map(ToGreeter::from))
      }
    }
  }

  fn read_request(
    &mut self,
    hash: &Hash,
    clock: impl Fn() -> console_operating_system_waiting::clock::Instant,
  ) -> Result<Step<(), Choice>, LoginWindowError> {
    let line = match self.input.read() {
      Ok(Some(line)) => line,
      Ok(None) => return Ok(Step::Again(())),
      Err(fault) => {
        console_core_logging::debug!("could not read the greeter's request: {fault}");

        return Err(LoginWindowError::GreeterLeft);
      }
    };

    let Ok(request) = from_greeter(&line);
    self.handle_request(request, hash, clock)
  }

  fn handle_request(
    &mut self,
    request: Option<FromGreeter>,
    hash: &Hash,
    clock: impl Fn() -> console_operating_system_waiting::clock::Instant,
  ) -> Result<Step<(), Choice>, LoginWindowError> {
    let reply = match request {
      Some(FromGreeter::Ready) => return Self::signal_ready(),
      Some(FromGreeter::Login(secret)) => {
        let Ok(reply) = self.patterns.check(&secret, hash, clock());
        Some(reply)
      }
      Some(FromGreeter::Fingerprint) => {
        let Ok(event) = Verifier::scan().run(&mut self.fingerprint);
        event.map(ToGreeter::from)
      }
      Some(FromGreeter::Terminal) => return Ok(Step::Halt(Choice::Terminal)),
      None => {
        console_core_logging::warn!("the greeter sent an unknown request");
        None
      }
    };

    self.respond(reply)
  }

  fn signal_ready() -> Result<Step<(), Choice>, LoginWindowError> {
    LocalServiceManager::run(console_operating_system::systemd::readiness::ready()).map_err(LoginWindowError::Starting)?;
    Ok(Step::Again(()))
  }

  fn respond(&mut self, reply: Option<ToGreeter>) -> Result<Step<(), Choice>, LoginWindowError> {
    let message = match reply {
      Some(message) => message,
      None => return Ok(Step::Again(())),
    };
    let Ok(()) = send(&mut self.output, &message);

    Ok(match message {
      ToGreeter::Welcome => Step::Halt(Choice::LoggedIn),
      ToGreeter::Failed(_)
      | ToGreeter::FingerprintAvailable
      | ToGreeter::FingerprintFailed
      | ToGreeter::Message(_) => Step::Again(()),
    })
  }
}

enum Ready {
  Greeter,
  Fingerprint,
}

fn listening(reading: &Reader<ChildStdout>, fingerprint: &Verifier) -> io::Result<Ready> {
  let Ok(buffered) = reading.buffered();

  match buffered {
    Buffered::Ready => return Ok(Ready::Greeter),
    Buffered::Empty => {}
  }

  let Ok(descriptor) = fingerprint.fd();
  let mut watched = vec![WatchSource::from((reading, Conditions::READABLE))];

  match descriptor {
    Some(scanner) => watched.push(WatchSource::from((scanner, Conditions::READABLE))),
    None => {}
  }

  wait_for_input(watched)
}

fn wait_for_input(watched: Vec<WatchSource<'_>>) -> io::Result<Ready> {
  const INTERVAL: console_core_time::Duration = console_core_time::Duration::new(30, 0);
  let received = iterate(watched, |mut descriptors| {
    Ok(
      match classify_io(wait_sources(&mut descriptors, Some(&INTERVAL))) {
        Ok(0) | Err((IoCondition::Interrupted, _)) => Step::Again(descriptors),
        Ok(_ready) => {
          let greeter = descriptors.first().map(|source| source.observed);
          let Ok(source) = ready_input(greeter);
          Step::Halt(Ok(source))
        }
        Err((_condition, fault)) => Step::Halt(Err(io::Error::from(fault))),
      },
    )
  });

  received.map_err(|Endless| io::Error::other("the greeter poll ended without a result"))?
}

fn ready_input(greeter: Option<Conditions>) -> Result<Ready, Never> {
  Ok(match greeter.reject(|flags| *flags == Conditions::EMPTY) {
    None => Ready::Fingerprint,
    Some(_ready) => Ready::Greeter,
  })
}

fn send(writing: &mut impl Write, message: &ToGreeter) -> Result<(), Never> {
  let Ok(line) = line_to_greeter(message);

  let wrote = writing.write_all(line.as_bytes());
  let flushed = match wrote {
    Ok(()) => writing.flush(),
    Err(why) => Err(why),
  };

  match flushed {
    Ok(()) => {}
    Err(why) => eprintln!("login-window: the greeter did not hear: {why}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn session_language_defaults_to_utf8_and_respects_pam() {
    for (system, pam, expected) in [
      (None, None, "C.UTF-8"),
      (Some("C"), None, "C.UTF-8"),
      (Some("POSIX"), Some("LANG="), "C.UTF-8"),
      (Some(""), None, "C.UTF-8"),
      (Some("en_US.UTF-8"), None, "en_US.UTF-8"),
      (Some("en_US.UTF-8"), Some("LANG=nl_BE.UTF-8"), "nl_BE.UTF-8"),
    ] {
      let Ok(mut command) = console_device_external_programs::Program::Sh.command();
      command.env("UNRELATED", "discard");
      let pairs = pam.into_iter().map(OsString::from).collect();
      let Ok(()) = session_environment(&mut command, system, pairs);

      assert!(
        command
          .get_envs()
          .eq([(OsStr::new("LANG"), Some(OsStr::new(expected)))])
      );
    }
  }

  #[derive(Default)]
  struct SessionPoll {
    calls: u32,
  }

  impl Polling for SessionPoll {
    fn wait(
      &mut self,
      descriptors: &mut [WatchSource<'_>],
      timeout: Option<console_core_time::Duration>,
    ) -> io::Result<Wake> {
      assert_eq!(
        timeout, None,
        "a session must never inherit a command budget"
      );
      assert_eq!(descriptors.len(), 1);
      self.calls = self.calls.within_limits_add(1);

      match self.calls {
        1 => Ok(Wake::Interrupted),
        2 => Ok(Wake::TimedOut),
        3 => LocalPolling.wait(descriptors, Some(console_core_time::Duration::from_secs(5))),
        _ => Err(io::Error::other("session fixture did not exit")),
      }
    }
  }

  #[test]
  fn only_the_session_process_exiting_ends_a_login() -> io::Result<()> {
    for (code, expected) in [("0", Ended::Well), ("7", Ended::Fell)] {
      let Ok(mut command) = console_device_external_programs::Program::Sh.command();
      command.args(["-c", "exit \"$1\"", "sh", code]);
      let mut polling = SessionPoll::default();
      let ended = run_session(&mut command, &mut polling, |_| Ok(()))
        .map_err(|why| io::Error::other(why.to_string()))?;

      assert_eq!(ended, expected);
      assert!(polling.calls >= 3);
    }

    Ok(())
  }

  #[test]
  fn startup_requires_an_explicit_worker_message_and_a_successful_launch() {
    assert!(matches!(session_started(0, [0]), Err(_rejected)));
    assert!(matches!(session_started(1, [0]), Err(_rejected)));
    assert!(matches!(session_started(1, STARTED), Ok(_started)));
    let signalled = std::cell::Cell::new(None);
    let Ok(mut missing) =
      console_device_external_programs::Program::Sh.command_from(Path::new("/dev/null"));
    let result = run_session(&mut missing, &mut LocalPolling, |_| {
      signalled.set(Some(()));
      Ok(())
    });
    assert!(matches!(result, Err(_rejected)));
    assert_eq!(signalled.get(), None);
  }

  #[test]
  fn a_session_entry_has_one_file_name() {
    let entry = SessionEntry::from_name("gamescope-session-steam.desktop");
    assert!(matches!(entry, Ok(_valid)));
    assert!(matches!(
      SessionEntry::from_name("other/gamescope-session-steam.desktop"),
      Err(LoginWindowError::NoDesktop(_))
    ));
  }

  #[test]
  fn every_way_this_starts_itself_reads_back_as_the_worker_it_means()
  -> Result<(), ValidationError> {
    let workers = [
      Worker::Greeter(Before::Boot),
      Worker::Greeter(Before::Desktop(Ended::Fell)),
      Worker::Desktop,
    ];

    for meant in workers {
      let Ok(words) = worker_words(meant, "someone");
      let read = asked(&words)?;

      assert_eq!(
        read,
        Arguments::Worker(meant, "someone".to_string()),
        "{words:?}"
      );
    }

    Ok(())
  }

  #[test]
  fn the_unit_line_is_the_window_letting_its_person_in() -> Result<(), ValidationError> {
    let unit = ["someone".to_string(), AUTOLOGIN.spelling.to_string()];
    let read = asked(&unit)?;

    assert_eq!(
      read,
      Arguments::Window("someone".to_string(), Autologin::Yes)
    );

    Ok(())
  }

  #[test]
  fn a_line_that_mixes_the_forms_is_refused() {
    let mixed = [
      vec!["someone", "--fell"],
      vec!["--session", "desktop", "someone", "--fell"],
      vec!["--session", "greeter", "someone", "--autologin"],
      vec!["--session", "lobby", "someone"],
      vec!["--autologin"],
    ];

    for words in mixed {
      let owned: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();

      assert!(matches!(asked(&owned), Err(_refusal)), "{words:?}");
    }
  }
}
