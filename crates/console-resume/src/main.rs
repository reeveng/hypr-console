//! The words this program is started with, and what each of them does.
//!
//! `console-session.service` starts it with no words at all, and no words is the
//! whole of what this desktop asks of it: put back what was open, once for this
//! compositor, and then keep saving what is on the screen. The other modes are
//! here because someone with a broken session needs a way to look at one and to
//! throw one away, and because `save` once is what a check presses.
//! The job queue persists each request before it starts. Recover it even when
//! there is no window snapshot or the compositor has already been restored.
//! The terminal shortcut calls `open-terminal` to reuse the focused shell's
//! working directory.
//!
//! ## No words does not mean `load`
//!
//! It did in the fork, and `load` closes every window before it starts anything.
//! Under `Restart=always` that made a crash indistinguishable from a log-in: the
//! desktop was swept and rebuilt five seconds later, in front of whoever was
//! using it. It is also what an accidental `cargo run` did to this machine.
//!
//! So no words is [`Mode::Default`], which puts back only if
//! `console_resume::already` says this compositor has not had it done yet, and
//! watches either way. `load` is the word for doing it now regardless, and it is
//! a word someone has to type.
//!
//! ## Nothing saved is not a fault, and asking for a session that is not there is
//!
//! `load` typed by a person names a session, and a name no one saved is worth a
//! word and a status: they asked for something that is not there. The desktop's
//! own first start asks for the same thing and means something else -- a machine
//! that has never saved a session has nothing to put back, which is what a first
//! start *is*. Told those apart by the mode rather than by the file, because
//! the file says the same thing to both.
//!
//! It was one sentence and both, which made the ordinary first start of a
//! fresh device exit 1 without ever reaching the watching -- and
//! `console-session` carries `ExecStopPost=console-report-crash`, so it said
//! so on the screen as a program that had fallen over. `Restart=always` then
//! started it again, the mark from the first attempt made the second one a
//! no-op, and it watched. The desktop worked; the notification was true about
//! the status and wrong about the desktop.
//!
//! ## A word this does not know stops it
//!
//! The fork took clap, which is a dependency and a help screen for a program
//! no one types. It is also what made `--help` harmless there and a swept desktop
//! here: with clap gone, an argument nothing recognises left no mode word, and no
//! mode word was `load`. The words are declared now, with `console-core-arguments`
//! reading them, so a word this does not know draws the usage and stops, and
//! that is the only thing an unknown word may do. A value is the word after its
//! flag, `--save-interval 30`, and the fork's `--save-interval=30` is one of the
//! words it does not know.

use console_core_iteration::reject::*;
use console_core_places::{LocalPlaces, Locations};
use console_core_time::Duration;
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use console_applications::terminal::Terminal;
use console_core_arguments::{
  Command, CommandLine, Flag, Operands, Presence, Reason, Subcommand, Takes, ValidationError,
  read_with,
};
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, LocalFiles, Writer};
use console_core_never::Never;
use console_core_words::Words;
use console_resume::already::Already;
use console_resume::ending::{self, Action, LocalEnding};
use console_resume::session::{
  Duplicates, LocalWatch, Really, Restore, RestoreServices, Restoring, Sessions, WatchServices,
};
use console_resume::{SAVE_EVERY, Unresumed};

const UNLESS_NAMED: &str = "default";

const SAVE_INTERVAL: Duration = Duration::from_secs(60);
const ADJUSTING_FOR: Duration = Duration::from_secs(60);

const WHERE: &str = "CONSOLE_RESUME_PATH";
const OPEN_TERMINAL: &str = "open-terminal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Mode {
  #[words(
    word = "default",
    about = "put back what was open, once for this compositor, then keep saving"
  )]
  Default,
  #[words(
    word = "save",
    about = "save open windows and the connected display setup"
  )]
  Save,
  #[words(
    word = "hibernate",
    about = "preserve all running processes in a system hibernation image"
  )]
  Hibernate,
  #[words(word = "watch", about = "keep saving what is on the screen")]
  Watch,
  #[words(word = "list", about = "the sessions that are saved")]
  List,
  #[words(
    word = "load",
    about = "close every window and put back the session, now"
  )]
  Load,
  #[words(
    word = "recall",
    about = "restore the display setup and move open workspaces"
  )]
  Recall,
  #[words(word = "clear", about = "throw away every session")]
  Clear,
  #[words(word = "delete", about = "throw away the session")]
  Delete,
  #[words(
    word = "checkpoint",
    about = "ask registered programs to protect their work and save the desktop layout"
  )]
  Checkpoint,
  #[words(
    word = "prepare-pause",
    about = "ask registered programs to protect pending work before a pause"
  )]
  PreparePause,
  #[words(
    word = "finish",
    about = "take a final snapshot and log out, reboot or power off"
  )]
  Finish,
}

impl Subcommand for Mode {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Mode::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Mode::about(self)
  }
}

struct Arguments {
  mode: Mode,
  name: String,
  ending: Option<Action>,
  progress: ending::Progress,
  save_interval: Duration,
  adjusting_for: Duration,
  really: Really,
  restoring: Restoring,
}

const LOAD_TIME: Flag = Flag {
  spelling: "--load-time",
  takes: Takes::Value("SECONDS"),
  about: "how long a program put back is given to open its windows",
};

const SIMULATE: Flag = Flag {
  spelling: "--simulate",
  takes: Takes::None,
  about: "say what it would do, and do none of it",
};

const ADJUST_CLIENTS_ONLY: Flag = Flag {
  spelling: "--adjust-clients-only",
  takes: Takes::None,
  about: "move what is open to where it was, and start nothing",
};

const SHOW_PROGRESS: Flag = Flag {
  spelling: "--show-progress",
  takes: Takes::None,
  about: "show progress and ask before exiting with unprotected work",
};

const COMMAND: Command = Command {
  name: "console-resume",
  about: "put back what was open, and keep saving what is on the screen",
  flags: &[
    SAVE_EVERY,
    LOAD_TIME,
    SIMULATE,
    ADJUST_CLIENTS_ONLY,
    SHOW_PROGRESS,
  ],
  operands: Operands::Optional("NAME|logout|reboot|poweroff"),
};

fn seconds(
  line: &CommandLine<Mode>,
  flag: Flag,
  unless: Duration,
) -> Result<Duration, ValidationError> {
  let said = line.parsed::<u64>(flag)?;

  Ok(match said {
    Some(seconds) => Duration::from_secs(seconds),
    None => unless,
  })
}

#[derive(Debug)]
enum Unstarted {
  Storage(SessionStorage),
  Pause(std::io::Error),
  Hibernation(std::io::Error),
  Resuming(Unresumed),
}

#[derive(Debug)]
enum SessionStorage {
  Homeless,
  Making(PathBuf, std::io::Error),
  NoSession(PathBuf),
}

impl std::fmt::Display for Unstarted {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unstarted::Pause(error) => write!(to, "could not prepare for pause: {error}"),
      Unstarted::Hibernation(error) => write!(to, "could not hibernate the session: {error}"),
      Unstarted::Storage(problem) => problem.fmt(to),
      Unstarted::Resuming(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::fmt::Display for SessionStorage {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Homeless => write!(to, "there is no home to keep a session in"),
      Self::Making(at, fault) => {
        write!(to, "{}: making it: {fault}", at.display())
      }
      Self::NoSession(at) => write!(
        to,
        "{} has no session in it, so the screen is left as it is",
        at.display()
      ),
    }
  }
}

impl std::error::Error for Unstarted {}

impl From<Unresumed> for Unstarted {
  fn from(fault: Unresumed) -> Self {
    Unstarted::Resuming(fault)
  }
}

fn interval(line: &CommandLine<Mode>) -> Result<Duration, ValidationError> {
  let save_interval = seconds(line, SAVE_EVERY, SAVE_INTERVAL)?;

  match save_interval.cmp(&Duration::ZERO) {
    std::cmp::Ordering::Equal => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: SAVE_EVERY.spelling,
        value: "0".to_string(),
      });

      Err(refusal)
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Ok(save_interval),
  }
}

fn finish_action(
  line: &CommandLine<Mode>,
  name: Option<&String>,
) -> Result<Action, ValidationError> {
  let operand = name.map_or("", String::as_str);

  match operand {
    "logout" => Ok(Action::Logout),
    "reboot" => Ok(Action::Reboot),
    "poweroff" => Ok(Action::Poweroff),
    other => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: "finish",
        value: other.to_owned(),
      });
      Err(refusal)
    }
  }
}

fn ending_action(
  line: &CommandLine<Mode>,
  mode: Mode,
) -> Result<Option<Action>, ValidationError> {
  let Ok(named) = line.operands();

  match (mode, named.first()) {
    (Mode::Hibernate | Mode::PreparePause, Some(name)) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(name.clone()));

      Err(refusal)
    }
    (Mode::Checkpoint, _) => Ok(Some(Action::Checkpoint)),
    (Mode::Finish, name) => finish_action(line, name).map(Some),
    (Mode::Hibernate | Mode::PreparePause, None)
    | (
      Mode::Default
      | Mode::Save
      | Mode::Watch
      | Mode::List
      | Mode::Load
      | Mode::Recall
      | Mode::Clear
      | Mode::Delete,
      _,
    ) => Ok(None),
  }
}

fn setting<T>(line: &CommandLine<Mode>, flag: Flag, present: T, absent: T) -> Result<T, Never> {
  let Ok(said) = line.presence(flag);

  Ok(match said {
    Presence::Present => present,
    Presence::Absent => absent,
  })
}

fn parse_arguments(words: &[String]) -> Result<Arguments, ValidationError> {
  let line = read_with::<Mode, String>(&COMMAND, words)?;
  let Ok(said) = line.subcommand();
  let Ok(named) = line.operands();
  let mode = said.map_or(Mode::Default, |specified| specified);
  let name = named
    .first()
    .reject(|_| mode == Mode::Finish)
    .map_or(UNLESS_NAMED, String::as_str);
  let save_interval = interval(&line)?;
  let adjusting_for = seconds(&line, LOAD_TIME, ADJUSTING_FOR)?;
  let ending = ending_action(&line, mode)?;
  let Ok(progress) = setting(
    &line,
    SHOW_PROGRESS,
    ending::Progress::Notify,
    ending::Progress::Idle,
  );
  let Ok(really) = setting(&line, SIMULATE, Really::Simulated, Really::Truly);
  let Ok(restoring) = setting(
    &line,
    ADJUST_CLIENTS_ONLY,
    Restoring::MovingWhatIsOpen,
    Restoring::StartingItAgain,
  );

  Ok(Arguments {
    mode,
    name: name.to_owned(),
    ending,
    progress,
    save_interval,
    adjusting_for,
    really,
    restoring,
  })
}

#[must_use = "this effect does nothing until it is run"]
fn where_sessions_live<Dependency: Locations>()
-> impl console_core_state_machine::portable::Effect<PathBuf, Unstarted, Dependency> {
  |locations: &mut Dependency| session_directory(locations)
}

fn session_directory(locations: &mut impl Locations) -> Result<PathBuf, Unstarted> {
  let Ok(configured) = locations.variable(WHERE);

  match configured {
    Some(said) => return Ok(PathBuf::from(said)),
    None => {}
  }

  let Ok(ours) = console_core_places::Base::Share.ours().run(locations);

  match ours {
    Some(ours_2) => Ok(ours_2.join(console_resume::APPLICATION)),
    None => Err(Unstarted::Storage(SessionStorage::Homeless)),
  }
}

fn pending_login(
  places: &mut impl Locations,
  files: &mut impl FileSystem,
) -> Result<Option<PathBuf>, Never> {
  let Ok(mark) = console_resume::already::mark().run(places);
  let Ok(already) = match &mark {
    Some(at) => console_resume::already::check(at).run(files),
    None => Ok(Already::CannotTell),
  };

  match already {
    Already::Restore => println!("this compositor has had its windows put back already"),
    Already::CannotTell => eprintln!(
      "nothing says which compositor this is, so a restart cannot be told from a log-in and nothing is put back"
    ),
    Already::NotYet => return Ok(mark),
  }

  Ok(None)
}

fn putting_back(
  sessions: &Sessions,
  name: &str,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Writer),
  desktop: &mut impl RestoreServices,
) -> Result<(), Unstarted> {
  let Ok(marker) = pending_login(places, files);
  let at = match marker {
    Some(at) => at,
    None => return Ok(()),
  };

  let put_back = sessions.loading_at_login(name).run(desktop)?;

  console_resume::already::mark_resumed(&at).run(files)?;

  report_login(put_back)
}

fn report_login(put_back: Restore) -> Result<(), Unstarted> {
  match put_back {
    Restore::Windows => {}
    Restore::NothingSaved(at) => {
      println!(
        "{} has nothing saved in it yet, so there is nothing to put back",
        at.display()
      );
    }
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn hibernate<Provider>(really: Really) -> impl Effect<(), Unstarted, Provider>
where
  Provider: console_operating_system_sleep::Hibernate<
      Target = console_operating_system_sleep::LiveSession,
      Error = std::io::Error,
    >,
{
  move |provider: &mut Provider| match really {
    Really::Simulated => {
      println!("would request hibernation of the running session");
      Ok(())
    }
    Really::Truly => {
      let _progress =
        console_operating_system_sleep::hibernate(console_operating_system_sleep::LiveSession)
          .run(provider)
          .map_err(Unstarted::Hibernation)?;
      Ok(())
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn prepare_pause<Provider: ending::Checkpoints>(
  really: Really,
) -> impl Effect<(), Unstarted, Provider> {
  move |provider: &mut Provider| match really {
    Really::Simulated => {
      println!("would ask registered programs to checkpoint before a pause");
      Ok(())
    }
    Really::Truly => provider
      .prepare_programs(
        console_operating_system::recovery::Reason::Pause,
        Duration::from_secs(3),
      )
      .map_err(Unstarted::Pause),
  }
}

struct Host<Places, Files, Watch, Ending> {
  sleep: console_resume::hibernate::Logind<console_core_external_programs::LocalPrograms>,
  places: Places,
  files: Files,
  watch: Watch,
  ending: Ending,
}

#[must_use = "this effect does nothing until it is run"]
fn run<
  Places: Locations,
  Files: FileSystem + Writer,
  Watch: WatchServices + RestoreServices,
  Ending: ending::Services,
>(
  asked: Arguments,
) -> impl Effect<(), Unstarted, Host<Places, Files, Watch, Ending>> {
  move |host: &mut Host<Places, Files, Watch, Ending>| run_with(&asked, host)
}

fn run_with(
  asked: &Arguments,
  host: &mut Host<
    impl Locations,
    impl FileSystem + Writer,
    impl WatchServices + RestoreServices,
    impl ending::Services,
  >,
) -> Result<(), Unstarted> {
  match asked.mode {
    Mode::Hibernate => return hibernate(asked.really).run(&mut host.sleep),
    Mode::PreparePause => return prepare_pause(asked.really).run(&mut host.ending),
    Mode::Default
    | Mode::Watch
    | Mode::Save
    | Mode::List
    | Mode::Load
    | Mode::Recall
    | Mode::Clear
    | Mode::Delete
    | Mode::Checkpoint
    | Mode::Finish => {}
  }

  run_session(asked, host)
}

fn run_session(
  asked: &Arguments,
  host: &mut Host<
    impl Locations,
    impl FileSystem + Writer,
    impl WatchServices + RestoreServices,
    impl ending::Services,
  >,
) -> Result<(), Unstarted> {
  let sessions = prepare_sessions(asked, &mut host.places, &mut host.files)?;

  match asked.ending {
    Some(action) => ending::run(&sessions, &asked.name, action, asked.progress)
      .run(&mut host.ending)
      .map_err(Unstarted::Resuming),
    None => resume(asked, &sessions, host),
  }
}

fn prepare_sessions(
  asked: &Arguments,
  places: &mut impl Locations,
  files: &mut impl FileSystem,
) -> Result<Sessions, Unstarted> {
  let at = where_sessions_live().run(places)?;

  match asked.ending {
    None => {
      filesystem::create_folders(&at)
        .run(files)
        .map_err(|fault| Unstarted::Storage(SessionStorage::Making(at.clone(), fault)))?;
    }
    Some(Action::Checkpoint | Action::Logout | Action::Reboot | Action::Poweroff) => {}
  }

  Ok(Sessions {
    at,
    adjusting_for: asked.adjusting_for,
    really: asked.really,
    restoring: asked.restoring,
    duplicates: Duplicates::OnePerProgram,
  })
}

fn resume(
  asked: &Arguments,
  sessions: &Sessions,
  host: &mut Host<
    impl Locations,
    impl FileSystem + Writer,
    impl WatchServices + RestoreServices,
    impl ending::Services,
  >,
) -> Result<(), Unstarted> {
  match asked.mode {
    Mode::Default => login(
      asked,
      sessions,
      &mut host.places,
      &mut host.files,
      &mut host.watch,
    ),
    Mode::Watch => sessions
      .watch(&asked.name, asked.save_interval)
      .run(&mut host.watch)
      .map_err(Unstarted::Resuming),
    Mode::Load => load(asked, sessions, &mut host.watch),
    Mode::List => list(sessions, &mut host.files),
    Mode::Save
    | Mode::Recall
    | Mode::Clear
    | Mode::Delete
    | Mode::Hibernate
    | Mode::PreparePause
    | Mode::Checkpoint
    | Mode::Finish => {
      manage(asked, sessions, &mut host.files, &mut host.watch).map_err(Unstarted::Resuming)
    }
  }
}

fn manage(
  asked: &Arguments,
  sessions: &Sessions,
  files: &mut impl FileSystem,
  desktop: &mut impl WatchServices,
) -> Result<(), Unresumed> {
  match asked.mode {
    Mode::Clear => sessions.clearing().run(desktop),
    Mode::Save => sessions.saving(&asked.name).run(desktop),
    Mode::Recall => sessions.recalling(&asked.name).run(desktop),
    Mode::Delete => sessions.deleting(&asked.name).run(files),
    Mode::Default
    | Mode::List
    | Mode::Load
    | Mode::Watch
    | Mode::Hibernate
    | Mode::PreparePause
    | Mode::Checkpoint
    | Mode::Finish => Ok(()),
  }
}

fn list(sessions: &Sessions, files: &mut impl FileSystem) -> Result<(), Unstarted> {
  let Ok(saved) = sessions.listing().run(files);

  match saved.first() {
    Some(_there_are_some) => {
      for name in saved {
        println!(" - {name}");
      }
    }
    None => println!("(no sessions saved)"),
  }

  Ok(())
}

fn login(
  asked: &Arguments,
  sessions: &Sessions,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Writer),
  desktop: &mut (impl WatchServices + RestoreServices),
) -> Result<(), Unstarted> {
  let Ok(()) = console_resume::session::resume_jobs(asked.really, asked.restoring).run(desktop);
  putting_back(sessions, &asked.name, places, files, desktop)?;

  sessions
    .watch_and_recall(&asked.name, asked.save_interval)
    .run(desktop)
    .map_err(Unstarted::Resuming)
}

fn load(
  asked: &Arguments,
  sessions: &Sessions,
  desktop: &mut (impl WatchServices + RestoreServices),
) -> Result<(), Unstarted> {
  let put_back = sessions.loading(&asked.name).run(desktop)?;

  match put_back {
    Restore::Windows => {
      let Ok(()) =
        console_resume::session::resume_jobs(asked.really, asked.restoring).run(desktop);

      Ok(())
    }
    Restore::NothingSaved(at) => Err(Unstarted::Storage(SessionStorage::NoSession(at))),
  }
}

fn main() -> ExitCode {
  let mut arguments = env::args_os().skip(1);
  let first = arguments.next();

  let Ok(code) = match first.as_deref().and_then(std::ffi::OsStr::to_str) {
    Some(ending::CAPTURE_WORKER) => capture(&arguments.collect::<Vec<_>>()),
    Some(OPEN_TERMINAL) => terminal(arguments.next()),
    Some(_) | None => command(first, arguments),
  };

  code
}

fn capture(arguments: &[std::ffi::OsString]) -> Result<ExitCode, Never> {
  Ok(match LocalWatch::run(ending::capture_worker(arguments)) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!("console-resume: {fault}");
      ExitCode::FAILURE
    }
  })
}

fn terminal(extra: Option<std::ffi::OsString>) -> Result<ExitCode, Never> {
  match extra {
    None => open_terminal(),
    Some(argument) => {
      console_core_logging::warn!(
        "unexpected argument {argument:?}; usage: console-resume {OPEN_TERMINAL}"
      );
      Ok(ExitCode::from(2))
    }
  }
}

fn command(
  first: Option<std::ffi::OsString>,
  arguments: impl Iterator<Item = std::ffi::OsString>,
) -> Result<ExitCode, Never> {
  let decoded = first
    .into_iter()
    .chain(arguments)
    .map(std::ffi::OsString::into_string);
  let words = match decoded.collect::<Result<Vec<_>, _>>() {
    Ok(decoded_words) => decoded_words,
    Err(word) => {
      eprintln!("console-resume: argument {word:?} is not UTF-8");
      return Ok(ExitCode::FAILURE);
    }
  };
  let asked = match parse_arguments(&words) {
    Ok(asked) => asked,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return Ok(ExitCode::from(code));
    }
  };

  execute(asked)
}

fn execute(asked: Arguments) -> Result<ExitCode, Never> {
  let services = LocalWatch::acquire().map(|watch| Host {
    sleep: console_resume::hibernate::Logind(console_core_external_programs::LocalPrograms),
    places: LocalPlaces,
    files: LocalFiles,
    watch,
    ending: LocalEnding::default(),
  });

  Ok(match run(asked).provide_with(services).run(&mut ()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(why) => {
      eprintln!("console-resume: {why}");

      ExitCode::FAILURE
    }
  })
}

fn open_terminal() -> Result<ExitCode, Never> {
  let active = match console_compositor::LocalCompositor::run(console_compositor::ask(
    console_compositor::ActiveWindow,
  )) {
    Ok(window) => window,
    Err(fault) => {
      console_core_logging::debug!("console-resume: {fault}");
      None
    }
  };
  let Ok(terminal) = Terminal::preferred();
  let directory = active.as_ref().and_then(|window| {
    let Ok(directory) = console_resume::terminal::shell_directory(window, &terminal);

    directory
  });

  match directory {
    Some(at) => {
      let Ok(mut in_directory) = terminal.command(Some(&at));
      let Err(fault) = console_core_external_programs::Effect::run(
        console_core_external_programs::replace_process(),
        &mut in_directory,
      );
      console_core_logging::debug!("opening the terminal in {}: {fault}", at.display());
    }
    None => {}
  }

  let Ok(mut command) = terminal.command(None);
  let Err(fault) = console_core_external_programs::Effect::run(
    console_core_external_programs::replace_process(),
    &mut command,
  );
  console_core_logging::warn!("opening the terminal: {fault}");

  Ok(ExitCode::FAILURE)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  fn words(said: &[&str]) -> Result<Vec<String>, Never> {
    Ok(said.iter().map(|word| (*word).to_string()).collect())
  }

  #[test]
  fn simulation_does_not_sleep_and_a_refusal_is_final() {
    struct Refusing(u32);

    impl console_operating_system_sleep::Hibernate for Refusing {
      type Target = console_operating_system_sleep::LiveSession;
      type Error = std::io::Error;

      fn hibernate(
        &mut self,
        _session: Self::Target,
      ) -> Result<console_operating_system_sleep::Progress, Self::Error> {
        self.0 = self.0.within_limits_add(1);
        Err(std::io::Error::other("inhibited"))
      }
    }

    let mut provider = Refusing(0);
    assert!(matches!(
      hibernate(Really::Simulated).run(&mut provider),
      Ok(())
    ));
    assert_eq!(provider.0, 0);
    assert!(matches!(
      hibernate(Really::Truly).run(&mut provider),
      Err(Unstarted::Hibernation(_))
    ));
    assert_eq!(provider.0, 1);
  }

  #[test]
  fn pause_checks_participants_without_taking_a_window_snapshot() -> Result<(), ValidationError> {
    #[derive(Default)]
    struct Refusing(Vec<(console_operating_system::recovery::Reason, Duration)>);

    impl ending::Checkpoints for Refusing {
      fn prepare_programs(
        &mut self,
        reason: console_operating_system::recovery::Reason,
        budget: Duration,
      ) -> std::io::Result<()> {
        self.0.push((reason, budget));
        Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
      }
    }

    let mut provider = Refusing::default();
    let Ok(dry) = words(&["prepare-pause", "--simulate"]);
    let asked = parse_arguments(&dry)?;
    assert_eq!(asked.mode, Mode::PreparePause);
    assert!(asked.ending.is_none());
    assert!(matches!(
      prepare_pause(asked.really).run(&mut provider),
      Ok(())
    ));
    assert!(provider.0.is_empty());
    let refused = prepare_pause(Really::Truly).run(&mut provider);
    assert_eq!(
      provider.0,
      [(
        console_operating_system::recovery::Reason::Pause,
        Duration::from_secs(3)
      )]
    );
    assert!(
      matches!(refused, Err(Unstarted::Pause(fault)) if fault.kind() == std::io::ErrorKind::TimedOut)
    );
    let Ok(named) = words(&["prepare-pause", "yesterday"]);
    assert_eq!(
      parse_arguments(&named)
        .map(|parsed| parsed.mode)
        .map_err(|refusal| refusal.reason),
      Err(Reason::ExtraArgument("yesterday".to_owned()))
    );
    Ok(())
  }

  #[test]
  fn hibernate_has_no_named_session_or_logout_action() -> Result<(), ValidationError> {
    let Ok(dry) = words(&["hibernate", "--simulate"]);
    let asked = parse_arguments(&dry)?;
    assert_eq!(asked.mode, Mode::Hibernate);
    assert_eq!(asked.really, Really::Simulated);
    assert!(asked.ending.is_none());
    let Ok(named) = words(&["hibernate", "yesterday"]);
    assert_eq!(
      parse_arguments(&named)
        .map(|parsed| parsed.mode)
        .map_err(|refusal| refusal.reason),
      Err(Reason::ExtraArgument("yesterday".to_owned()))
    );
    Ok(())
  }

  #[test]
  fn no_words_at_all_is_what_the_unit_starts() -> Result<(), ValidationError> {
    let Ok(none) = words(&[]);
    let asked = parse_arguments(&none)?;

    assert_eq!(asked.mode, Mode::Default);
    assert_eq!(asked.name, "default".to_string());

    Ok(())
  }

  #[test]
  fn no_words_is_not_the_mode_that_closes_every_window() -> Result<(), ValidationError> {
    let Ok(none) = words(&[]);
    let asked = parse_arguments(&none)?;

    assert_ne!(
      asked.mode,
      Mode::Load,
      "a bare run of this program must not sweep the desktop"
    );

    Ok(())
  }

  #[test]
  fn a_word_this_does_not_know_is_refused_rather_than_read_as_no_word_at_all() {
    for unknown in [
      "--help",
      "--version",
      "sideways",
      "--save-duplicate-pids",
      "--save-interval=30",
    ] {
      let Ok(said) = words(&[unknown]);

      assert!(
        matches!(parse_arguments(&said), Err(_refusal)),
        "{unknown} was read as no word at all, which is the mode that sweeps the desktop"
      );
    }
  }

  #[test]
  fn a_mode_no_one_here_says_names_the_ones_that_are_said() {
    let Ok(said) = words(&["sideways"]);
    let why = match parse_arguments(&said) {
      Err(why) => format!("{why}\n\n{}", why.usage),
      Ok(_no_such_mode) => "sideways was read as a mode".to_string(),
    };

    assert!(why.contains("delete"), "{why}");
  }

  #[test]
  fn the_mode_is_a_word_and_the_name_is_the_word_after_it() -> Result<(), ValidationError> {
    let Ok(said) = words(&["load", "yesterday"]);
    let asked = parse_arguments(&said)?;

    assert_eq!(asked.mode, Mode::Load);
    assert_eq!(asked.name, "yesterday".to_string());

    Ok(())
  }

  #[test]
  fn a_flag_is_read_wherever_it_stands_among_the_words() -> Result<(), ValidationError> {
    let Ok(said) = words(&["save", "--load-time", "5", "nightly", "--simulate"]);
    let asked = parse_arguments(&said)?;

    assert_eq!(asked.mode, Mode::Save);
    assert_eq!(asked.name, "nightly".to_string());
    assert_eq!(asked.adjusting_for, Duration::from_secs(5));
    assert_eq!(asked.really, Really::Simulated);

    Ok(())
  }

  #[test]
  fn saving_every_nought_seconds_is_refused_rather_than_spun_on() {
    let Ok(said) = words(&["--save-interval", "0"]);

    assert_eq!(
      parse_arguments(&said)
        .map(|asked| asked.save_interval)
        .map_err(|refusal| refusal.reason),
      Err(Reason::InvalidValue {
        of: SAVE_EVERY.spelling,
        value: "0".to_string()
      })
    );
  }
}
