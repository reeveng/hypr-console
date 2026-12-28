//! Linux process execution, including the desktop's launch and timing policy.
//!
//! systemd scopes are used when available. Otherwise the Linux lifetime adapter
//! starts a new session. Every detached child is reaped as soon as it exits.
//! Captured runs close standard input and drain both output pipes without blocking
//! either one. A read failure still closes both pipes and reaps the child.
//!
//! A fork is a captured run somebody may want to stop. [`fork`] starts it
//! bound to whoever started it and in a process group of its own, and hands it
//! back before anything is read, so its [`ProcessIdentity`] can be kept where an
//! interrupt is decided. [`finished`] then reads both streams while it waits
//! rather than before: something the fork started and left holding the pipe
//! would otherwise hold back the answer, and waiting ends the group the moment
//! the fork itself has ended.
//!
//! [`ProcessIdentity`]: console_operating_system_process_supervision_local::ProcessIdentity

use console_operating_system_linux_systemd::LocalSystemd;
use console_response_times::LocalTiming;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use console_core_internal_programs::{InternalPrograms, LocalInternalPrograms};
use console_core_never::Never;
use console_core_processes::PrivateLine;
use console_core_processes::commands;
pub use console_core_processes::commands::{
  COMMAND_BUDGET, CaptureBudget, capture_command, capture_stdout, command_status,
};
use console_core_time::monotonic_time;
use console_operating_system_linux_systemd::{Wrapped, command_in_a_scope_of_its_own};
use console_operating_system_process_supervision_local::{
  BoundToParent, Forked, LocalSupervision, start_command_in_own_session,
};
use console_program_contract::{Executable, ExitStatus};
use console_program_lifetime::{Detached, let_go, supervision};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Completion, Launch, Platform, Report, Stream, Streams};
use console_waiting::clock::SystemMonotonicClock;

use super::executables;

pub type Invocation = console_program_runtime::commands::Invocation<PathBuf>;

pub fn pressed_here(command: &mut Command) -> Result<(), Never> {
  let executable = match LocalInternalPrograms.current_executable() {
    Ok(path) => Some(path),
    Err(_unavailable) => None,
  };
  let origin = executable
    .as_deref()
    .and_then(Path::file_name)
    .and_then(OsStr::to_str);
  let name = match origin {
    Some(name) => name,
    None => "",
  };

  LocalTiming::run(console_response_times::pressed(command, name))
}

pub fn check_output(response: Output) -> io::Result<()> {
  console_core_external_programs::checked_bytes(response).map(|_| ())
}

#[must_use = "this effect does nothing until it is run"]
pub fn alongside_process(
  invocation: &Invocation,
  streams: Streams,
) -> impl Effect<BoundToParent, io::Error, Linux> {
  move |platform: &mut Linux| platform.alongside(invocation, streams)
}

#[must_use = "this effect does nothing until it is run"]
pub fn fork(invocation: &Invocation, streams: Streams) -> impl Effect<Forked, io::Error, Linux> {
  move |platform: &mut Linux| platform.fork(invocation, streams, None)
}

#[must_use = "this effect does nothing until it is run"]
pub fn fork_private(
  invocation: &Invocation,
  input: PrivateLine,
) -> impl Effect<Forked, io::Error, Linux> {
  move |platform: &mut Linux| platform.fork(invocation, Streams::QUIET, Some(input))
}

pub fn invocation(words: &[String]) -> Result<Option<Invocation>, Never> {
  Ok(words.split_first().map(|(program, arguments)| Invocation {
    program: PathBuf::from(program),
    arguments: arguments.to_vec(),
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
  Pressed,
  Background,
  Inherited,
}

pub struct Linux {
  pub timing: Timing,
  query_timeout: Option<console_core_time::Duration>,
  executables: executables::Cache,
  systemd: LocalSystemd,
}

impl Linux {
  pub fn new(timing: Timing) -> Result<Self, Never> {
    Ok(Self {
      timing,
      query_timeout: None,
      executables: executables::Cache::default(),
      systemd: LocalSystemd::default(),
    })
  }

  #[doc = "Bound captured background queries and keep machine-readable answers independent of the desktop language."]
  pub fn for_queries(time: console_core_time::Duration) -> Result<Self, Never> {
    let Ok(background) = Self::new(Timing::Background);

    Ok(Self {
      query_timeout: Some(time),
      ..background
    })
  }

  fn alongside(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
  ) -> io::Result<BoundToParent> {
    let Ok(mut command) = self.prepare(invocation, streams);

    let launched = LocalSupervision::run(supervision::alongside(&mut command));

    self.executables.launched(&invocation.program, launched)
  }

  fn fork(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
    input: Option<PrivateLine>,
  ) -> io::Result<Forked> {
    let Ok(mut command) = self.prepare(invocation, streams);

    match input {
      Some(line) => line.attach(&mut command)?,
      None => {
        command.stdin(Stdio::null());
      }
    }

    let launched = LocalSupervision::run(supervision::in_group(&mut command));

    self.executables.launched(&invocation.program, launched)
  }

  fn prepare(&self, invocation: &Invocation, streams: Streams) -> Result<Command, Never> {
    let Ok(mut command) = console_core_external_programs::command_for(&invocation.program);
    command.args(&invocation.arguments);
    let Ok(()) = self.configure(&mut command, streams);

    Ok(command)
  }

  fn configure(&self, command: &mut Command, streams: Streams) -> Result<(), Never> {
    let (Ok(stdout), Ok(stderr)) = (stdio(streams.stdout), stdio(streams.stderr));
    command.stdout(stdout).stderr(stderr);

    match self.timing {
      Timing::Pressed => pressed_here(command),
      Timing::Background => console_response_times::not_a_press(command),
      Timing::Inherited => Ok(()),
    }
  }
}

impl Platform for Linux {
  type Executable = PathBuf;
  type Error = io::Error;

  fn resolve(&mut self, executable: Executable) -> io::Result<PathBuf> {
    match executable {
      Executable::External(program) => {
        let Ok(now) =
          console_core_time::Effect::run(monotonic_time(), &mut &SystemMonotonicClock);

        self.executables.executable(program, now)
      }
      Executable::Internal(program) => {
        let Ok(at) = LocalInternalPrograms::run(program.at());

        Ok(at)
      }
    }
  }

  fn run(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
    report: Option<Report<'_>>,
  ) -> io::Result<Completion> {
    let Ok(mut command) = self.run_command(invocation, streams);

    let budget = match self.query_timeout {
      Some(time) => {
        command.env("LC_ALL", "C.UTF-8");
        CaptureBudget {
          time,
          ..COMMAND_BUDGET
        }
      }
      None => COMMAND_BUDGET,
    };
    let launched = commands::start_command().run(&mut command);
    let started = self.executables.launched(&invocation.program, launched)?;
    let Ok(mut reporting) = Lines::new(report);
    let output = commands::collect_child(started, budget, &mut reporting)?;
    reporting.finish()?;

    completion(output)
  }

  fn spawn(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
    launch: Launch,
  ) -> io::Result<()> {
    match (streams.stdout, streams.stderr) {
      (Stream::Capture, _) | (_, Stream::Capture) => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "a detached launch cannot capture output",
        ));
      }
      _ => {}
    }

    let mut command = match launch {
      Launch::Background => {
        let Ok(command) = self.prepare(invocation, streams);

        command
      }
      Launch::Application => {
        let Ok(mut command) = self.spawn_for_application(invocation);

        let Ok(()) = self.configure(&mut command, streams);

        command
      }
    };

    let launched = console_program_lifetime::Effect::run(let_go(), &mut command);
    let started = self.executables.launched(&invocation.program, launched)?;

    let Ok(()) = reap_in_background(started);

    Ok(())
  }
}

impl Linux {
  fn run_command(&mut self, invocation: &Invocation, streams: Streams) -> Result<Command, Never> {
    let Ok(mut command) = self.prepare(invocation, streams);

    match streams.stdout {
      Stream::Capture => {
        command.stdin(Stdio::null());
      }
      Stream::Inherit | Stream::Discard => {}
    }

    Ok(command)
  }

  fn spawn_for_application(&mut self, invocation: &Invocation) -> Result<Command, Never> {
    let Ok((wrapped, mut command)) =
      command_in_a_scope_of_its_own(None, invocation.program.as_os_str(), &invocation.arguments)
        .run(&mut self.systemd);

    match wrapped {
      Wrapped::InAScope => {}
      Wrapped::AsItWasHandedIn => {
        let Ok(()) = start_command_in_own_session().run(&mut command);
      }
    }

    Ok(command)
  }
}

pub fn finished(mut started: Forked, report: Option<Report<'_>>) -> io::Result<Completion> {
  let Ok(printing) = started.take_stdout();
  let Ok(complaints) = started.take_stderr();
  let Ok(mut reporting) = Lines::new(report);
  let output = commands::collect(
    &mut started,
    (printing, complaints),
    Forked::try_wait,
    COMMAND_BUDGET,
    &mut reporting,
  )?;
  reporting.finish()?;

  completion(output)
}

struct Lines<'a> {
  reporter: Option<Report<'a>>,
  partial: Vec<u8>,
}

impl<'a> Lines<'a> {
  fn new(reporter: Option<Report<'a>>) -> Result<Self, Never> {
    Ok(Self {
      reporter,
      partial: Vec::new(),
    })
  }

  fn finish(self) -> io::Result<()> {
    match (self.reporter, self.partial.as_slice()) {
      (Some(reporter), [_, ..]) => {
        let line = std::str::from_utf8(&self.partial).map_err(io::Error::other)?;
        let Ok(()) = reporter.line(line);
      }
      (None, _) | (Some(_), []) => {}
    }

    Ok(())
  }
}

impl commands::OutputReport for Lines<'_> {
  fn wrote(&mut self, bytes: &[u8]) -> io::Result<()> {
    let reporter = match self.reporter.as_deref_mut() {
      Some(reporter) => reporter,
      None => return Ok(()),
    };

    for part in bytes.split_inclusive(|byte| *byte == b'\n') {
      self.partial.extend_from_slice(part);

      match part.last() {
        Some(b'\n') => {
          let line = std::str::from_utf8(&self.partial).map_err(io::Error::other)?;
          let Ok(()) = reporter.line(line);
          self.partial.clear();
        }
        Some(_) | None => {}
      }
    }

    Ok(())
  }
}

fn completion(capture: Output) -> io::Result<Completion> {
  let output = String::from_utf8(capture.stdout)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, format!("stdout: {fault}")))?;
  let error_output = String::from_utf8(capture.stderr)
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, format!("stderr: {fault}")))?;

  Ok(Completion {
    output,
    error_output,
    status: match capture.status.code() {
      Some(0) => ExitStatus::Success,
      code @ (Some(_) | None) => ExitStatus::Failure(code),
    },
  })
}

pub fn reap_in_background(started: Detached) -> Result<(), Never> {
  console_core_effect::portable::Effect::run(
    super::reaper::reap(started),
    &mut super::reaper::LocalReaper,
  )
}

fn stdio(stream: Stream) -> Result<Stdio, Never> {
  Ok(match stream {
    Stream::Capture => Stdio::piped(),
    Stream::Inherit => Stdio::inherit(),
    Stream::Discard => Stdio::null(),
  })
}
