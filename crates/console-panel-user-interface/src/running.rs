//! Starting things, and not waiting for them where waiting would be felt.
//!
//! `left_running` is the one call here that a person made happen: someone
//! pressed a row and an application starts. So it stamps the press, and the
//! three that no one pressed -- asking a program a question, saying something
//! on the bar, drawing a picture in the background -- take the stamp back off,
//! because the environment is inherited and a stamp handed on is a wait
//! measured from a press that was already answered.
//!
//! **A program let go of is still a child of whoever started it.** [`Detached`](console_program_lifetime::Detached)
//! holds one so that it can be reaped and never ends it, and nothing here was
//! doing the reaping: every application started from a row and every notification
//! said stayed in the process table as a dead entry until the panel that
//! started it exited. Read on the device that was eleven notifications panels, a
//! browser and everything else someone had opened and closed that afternoon.
//!
//! A row that asks for something to be run to the end rather than started and
//! left is not started here: it is a task, and `tasks` waits for it on a
//! thread of its own, because the thread that pressed it is the one holding
//! the frame, and a panel that stops drawing while a program runs is a panel
//! nobody can put away.
//!
//! Detached children are watched by the process reaper and are reaped
//! the moment it ends. It used to be held in a list and swept the next time
//! something was started, which was bounded while every panel was a process
//! that exited when it closed. The panels are held by one resident program
//! now, and a sweep that waits for the next press is a dead entry under the
//! host for as long as nobody presses anything -- which is exactly the state
//! a closed panel is meant to cost nothing in.

use crate::handoff;
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::{InternalProgram, LocalInternalPrograms};
use console_core_time::Duration;
use std::{io, path::PathBuf};

use console_device_external_programs::Program;
use console_core_never::Never;
use console_operating_system::program_runtime::commands::{Linux, Timing};
use console_program_contract::{Command, Executable};
pub use console_program_runtime::Effect;
use console_program_runtime::commands::{self, Launch, Platform, Streams};

pub use console_operating_system::program_runtime::commands::spawn_in_background;

fn window_id(program: &str, arguments: &[String]) -> Result<Option<&'static str>, Never> {
  match arguments {
    [] => {}
    [_, ..] => return Ok(None),
  }

  let Ok(books) = InternalProgram::Books.name();
  let Ok(notes) = InternalProgram::Notes.name();
  let windows = [
    (InternalProgram::Books, books),
    (InternalProgram::Notes, notes),
    (InternalProgram::Files, "files"),
    (InternalProgram::Downloads, "downloads"),
    (InternalProgram::Music, "music"),
  ];

  Ok(windows.into_iter().find_map(|(internal, app)| {
    let Ok(name) = internal.name();
    let Ok(path) = internal.path();

    ([&name, &path].contains(&&program)).then_some(app)
  }))
}

pub enum ApplicationFocus {
  Focused,
  LaunchNeeded,
}

pub fn focus_open_application(
  program: &str,
  arguments: &[String],
) -> Result<ApplicationFocus, Never> {
  let Ok(window) = window_id(program, arguments);
  let app = match window {
    Some(app) => app,
    None => return Ok(ApplicationFocus::LaunchNeeded),
  };
  let Ok(existing) = crate::picker::existing_window(app);

  match existing {
    crate::picker::WindowOwner::Live => {}
    crate::picker::WindowOwner::Absent => return Ok(ApplicationFocus::LaunchNeeded),
  }

  focus_open_application_with_app(app)
}

fn focus_open_application_with_app(app: &str) -> Result<ApplicationFocus, Never> {
  let Ok(focused) =
    console_compositor::LocalCompositor::run(console_compositor::focus_application(app));

  Ok(match focused {
    console_compositor::DispatchResult::Success => ApplicationFocus::Focused,
    console_compositor::DispatchResult::Failure(_) => ApplicationFocus::LaunchNeeded,
  })
}

pub fn open_application(arguments: &[String]) -> Result<(), Never> {
  let (program, rest) = match arguments.split_first() {
    Some(words) => words,
    None => return Ok(()),
  };
  open_program(arguments, program, rest)
}

fn open_program(arguments: &[String], program: &str, rest: &[String]) -> Result<(), Never> {
  let Ok(panel) = handoff::resident_panel(program, rest);

  match panel {
    Some(who) => {
      let Ok(from) = crate::whose::name();

      match handoff::LocalHandoff::run(handoff::open_resident((who, &from), rest)) {
        Ok(()) => return Ok(()),
        Err(fault) => console_core_logging::debug!("opening {who} through its launcher: {fault}"),
      }
    }
    None => {}
  }

  let Ok(focused) = focus_open_application(program, rest);

  open_focused(arguments, focused)
}

fn open_focused(arguments: &[String], focused: ApplicationFocus) -> Result<(), Never> {
  match focused {
    ApplicationFocus::Focused => Ok(()),
    ApplicationFocus::LaunchNeeded => pressed(left_running(arguments)),
  }
}

pub fn background<Value, Failure>(
  effect: impl Effect<Value, Failure, Linux>,
) -> Result<Value, Failure> {
  let Ok(mut platform) = Linux::new(Timing::Background);

  effect.run(&mut platform)
}

pub fn pressed<Value, Failure>(
  effect: impl Effect<Value, Failure, Linux>,
) -> Result<Value, Failure> {
  let Ok(mut platform) = Linux::new(Timing::Pressed);

  effect.run(&mut platform)
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_output<CommandPlatform: Platform>(
  program: Program,
  rest: &[&str],
) -> impl Effect<String, Never, CommandPlatform> {
  move |platform: &mut CommandPlatform| {
    let Ok(command) = Command::external(program, rest);

    run_command_output(&command).run(platform)
  }
}

pub use console_program_runtime::commands::run_command_output;

pub fn words_of(command: &Command) -> Result<Vec<String>, Never> {
  let program = match command.program {
    Executable::External(external) => {
      let Ok(name) = external.name();

      name.to_owned()
    }
    Executable::Internal(internal) => {
      let Ok(path) = LocalInternalPrograms::run(internal.at());

      match path.into_os_string().into_string() {
        Ok(text) => text,
        Err(unrepresentable) => {
          console_core_logging::warn!(
            "console-panel: a command label cannot represent {unrepresentable:?}"
          );

          return Ok(Vec::new());
        }
      }
    }
  };

  Ok(
    std::iter::once(program)
      .chain(command.arguments.iter().cloned())
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn and_waited<ThreadService: Threads>(
  arguments: Vec<String>,
) -> impl Effect<(), io::Error, ThreadService> {
  on_exit(arguments, |_exit| {})
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
  Success,
  Failure { said: String },
}

pub trait Threads {
  type Commands: Platform<Executable = PathBuf, Error: std::fmt::Display>;

  fn launch(&mut self, work: impl FnOnce(&mut Self::Commands) + Send + 'static)
  -> io::Result<()>;
}

pub struct LocalThreads;

impl LocalThreads {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide(Self).run(&mut ())
  }
}

impl Threads for LocalThreads {
  type Commands = Linux;

  fn launch(
    &mut self,
    work: impl FnOnce(&mut Self::Commands) + Send + 'static,
  ) -> io::Result<()> {
    crate::background_work::Pool::run(crate::background_work::PROCESS_JOBS.commands.submit(
      move || {
        let Ok(mut platform) = Linux::new(Timing::Background);
        work(&mut platform);
      },
    ))
  }
}

impl Exit {
  fn completed(
    status: console_program_contract::ExitStatus,
    diagnostics: &str,
  ) -> Result<Self, Never> {
    Ok(match status {
      console_program_contract::ExitStatus::Success => Self::Success,
      console_program_contract::ExitStatus::Failure(_)
      | console_program_contract::ExitStatus::Interrupt => Self::Failure {
        said: diagnostics.trim().to_owned(),
      },
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn on_exit<ThreadService: Threads>(
  arguments: Vec<String>,
  then: impl FnOnce(Exit) + Send + 'static,
) -> impl Effect<(), io::Error, ThreadService> {
  move |threads: &mut ThreadService| {
    threads.launch(move |platform| {
      let Ok(invocation) =
        console_operating_system::program_runtime::commands::invocation(&arguments);
      let command = match invocation {
        Some(resolved) => resolved,
        None => return,
      };
      let exit = match commands::run_invocation(&command, Streams::COLLECT, None).run(platform) {
        Ok(completion) => {
          let Ok(outcome) = Exit::completed(completion.status, &completion.error_output);
          outcome
        }
        Err(fault) => Exit::Failure {
          said: format!("{} would not start: {fault}", command.program.display()),
        },
      };

      then(exit);
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn left_running<CommandPlatform>(
  arguments: &[String],
) -> impl Effect<(), Never, CommandPlatform>
where
  CommandPlatform: Platform<Executable = PathBuf>,
  CommandPlatform::Error: std::fmt::Display,
{
  move |platform: &mut CommandPlatform| {
    let Ok(resolved) = console_operating_system::program_runtime::commands::invocation(arguments);
    let invocation = match resolved {
      Some(command) => command,
      None => return Ok(()),
    };

    match commands::spawn_invocation(&invocation, Streams::QUIET, Launch::Application)
      .run(platform)
    {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("left_running: nothing started: {fault}"),
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn start_in_background<CommandPlatform: Platform>(
  command: &Command,
) -> impl Effect<(), CommandPlatform::Error, CommandPlatform> {
  commands::spawn(command, Streams::QUIET, Launch::Background)
}

pub const PATIENCE: Duration = Duration::from_secs(45);

pub const SETTLING: Duration = Duration::from_millis(250);

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_external_programs::ExternalCommand as _;

  use console_operating_system_waiting::{Outcome, Ready, Schedule, until};

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn only_plain_launches_of_single_window_apps_can_reuse_a_window() {
    let Ok(files) = InternalProgram::Files.path();
    let Ok(notes) = InternalProgram::Notes.name();
    assert_eq!(window_id(files, &[]), Ok(Some("files")));
    assert_eq!(window_id(notes, &[]), Ok(Some(notes)));
    assert_eq!(window_id(files, &["/folder".to_owned()]), Ok(None));
    assert_eq!(
      window_id("/somewhere/console-application-notes", &[]),
      Ok(None)
    );
  }

  #[test]
  fn a_program_let_go_is_reaped_when_it_ends_rather_than_at_the_next_press() -> Result<(), Failure>
  {
    let mut ending = Program::True.command()?;
    let started = spawn_in_background().run(&mut ending)?;
    let at = std::path::PathBuf::from(format!("/proc/{}", started.id));

    let gone = prepare_gone(&at)?;

    assert_eq!(
      gone,
      Ok(Outcome::Happened),
      "{} is still in the process table after it ended, so a host that stays up holds a \
             dead entry for every picture it asked for until someone presses something",
      at.display()
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_gone(at: &PathBuf) -> Result<core::result::Result<Outcome, Never>, Failure> {
    let patience = Schedule::of(Duration::from_secs(5))?;
    Ok(console_operating_system_waiting::clock::LiveClock::run(until(
      patience,
      || {
        let state = match console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::metadata(at),
        ) {
          Ok(_still_in_proc) => Ready::NotYet,
          Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
            ::core::cmp::Ordering::Equal => Ready::Yes,
            ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Ready::NotYet,
          },
        };
        Ok(state)
      },
    )))
  }

  #[test]
  fn a_program_of_ours_is_run_from_beside_this_one_and_not_from_whatever_path_says()
  -> Result<(), Failure> {
    let runs = console_program_contract::Command::internal(InternalProgram::Files, &["/music"])?;
    let at = LocalInternalPrograms::run(InternalProgram::Files.at())?;
    let program = at.to_str().ok_or("the fixture program path is not UTF-8")?;

    assert_eq!(
      words_of(&runs),
      Ok(vec![program.to_owned(), "/music".to_string()]),
      "a panel asked to run files ran the name, which is the installed copy rather than the one \
             staged or built beside it"
    );

    Ok(())
  }

  #[test]
  fn a_program_somebody_else_wrote_is_run_by_its_name() -> Result<(), Failure> {
    let runs = console_program_contract::Command::external(Program::True, &[])?;

    assert_eq!(words_of(&runs), Ok(vec!["true".to_string()]));

    Ok(())
  }
}
