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
//! [`ProcessIdentity`]: crate::program_lifetime::ProcessIdentity

use crate::systemd::LocalSystemd;
use console_response_times::LocalTiming;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use crate::program_lifetime::{BoundToParent, Forked, alongside, forked, hooks};
use crate::systemd::{Wrapped, command_in_a_scope_of_its_own};
use console_core_never::Never;
use console_core_processes::commands;
pub use console_core_processes::commands::{
  COMMAND_BUDGET, CaptureBudget, capture_command, capture_stdout, command_status,
};
use console_core_time::monotonic_time;
use console_program_contract::{Executable, ExitStatus};
use console_program_lifetime::{Detached, let_go};
use console_program_runtime::Effect;
use console_program_runtime::commands::{Completion, Launch, Platform, Report, Stream, Streams};
use console_waiting::clock::SystemMonotonicClock;

use super::executables;

pub type Invocation = console_program_runtime::commands::Invocation<PathBuf>;

pub fn check_output(response: Output) -> io::Result<()> {
  match response.status.code() {
    Some(0) => return Ok(()),
    Some(_) | None => {}
  }

  let stderr = std::str::from_utf8(&response.stderr).map_err(|fault| {
    io::Error::new(
      io::ErrorKind::InvalidData,
      format!(
        "The command exited with {} and printed unreadable diagnostics: {fault}",
        response.status
      ),
    )
  })?;
  let mut lines: Vec<_> = stderr.trim().lines().rev().take(10).collect();

  match lines.as_slice() {
    [] => Err(io::Error::other(format!(
      "The command exited with {}.",
      response.status
    ))),
    _diagnostic => {
      lines.reverse();
      Err(io::Error::other(lines.join("\n")))
    }
  }
}

#[must_use]
pub fn alongside_process(
  invocation: &Invocation,
  streams: Streams,
) -> impl Effect<BoundToParent, io::Error, Linux> {
  move |platform: &mut Linux| platform.alongside(invocation, streams)
}

#[must_use]
pub fn fork(invocation: &Invocation, streams: Streams) -> impl Effect<Forked, io::Error, Linux> {
  move |platform: &mut Linux| platform.fork(invocation, streams)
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
  executables: executables::Cache,
}

impl Linux {
  pub fn new(timing: Timing) -> Result<Self, Never> {
    Ok(Self {
      timing,
      executables: executables::Cache::default(),
    })
  }

  fn alongside(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
  ) -> io::Result<BoundToParent> {
    let Ok(mut command) = self.prepare(invocation, streams);

    let launched = crate::Effect::run(alongside(), &mut command);

    self.executables.launched(&invocation.program, launched)
  }

  fn fork(&mut self, invocation: &Invocation, streams: Streams) -> io::Result<Forked> {
    let Ok(mut command) = self.prepare(invocation, streams);

    command.stdin(Stdio::null());

    let launched = crate::Effect::run(forked(), &mut command);

    self.executables.launched(&invocation.program, launched)
  }

  fn prepare(&self, invocation: &Invocation, streams: Streams) -> Result<Command, Never> {
    let mut command = Command::new(&invocation.program);
    command.args(&invocation.arguments);
    let Ok(()) = self.configure(&mut command, streams);

    Ok(command)
  }

  fn configure(&self, command: &mut Command, streams: Streams) -> Result<(), Never> {
    let (Ok(stdout), Ok(stderr)) = (stdio(streams.stdout), stdio(streams.stderr));
    command.stdout(stdout).stderr(stderr);

    match self.timing {
      Timing::Pressed => LocalTiming::run(console_response_times::pressed_here(command)),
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
        let Ok(at) = console_core_internal_programs::LocalInternalPrograms::run(program.at());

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
    let Ok(mut command) = self.prepare(invocation, streams);

    match streams.stdout {
      Stream::Capture => {
        command.stdin(Stdio::null());
      }
      Stream::Inherit | Stream::Discard => {}
    }

    let launched = command.spawn();
    let started = self.executables.launched(&invocation.program, launched)?;
    let Ok(mut reporting) = Lines::new(report);
    let output = commands::collect_child(started, COMMAND_BUDGET, &mut reporting)?;
    reporting.finish()?;

    completion(output)
  }

  fn spawn(
    &mut self,
    invocation: &Invocation,
    streams: Streams,
    launch: Launch,
  ) -> io::Result<()> {
    match ::core::primitive::bool::then_some(
      streams.stdout == Stream::Capture || streams.stderr == Stream::Capture,
      (),
    ) {
      ::core::option::Option::Some(()) => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidInput,
          "a detached launch cannot capture output",
        ));
      }
      ::core::option::Option::None => {}
    }

    let mut command = match launch {
      Launch::Background => {
        let Ok(command) = self.prepare(invocation, streams);

        command
      }
      Launch::Application => {
        let Ok((wrapped, mut command)) = LocalSystemd::run(command_in_a_scope_of_its_own(
          None,
          invocation.program.as_os_str(),
          &invocation.arguments,
        ));

        match wrapped {
          Wrapped::InAScope => {}
          Wrapped::AsItWasHandedIn => {
            let Ok(()) = hooks::detach(&mut command);
          }
        }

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
  crate::Effect::run(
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
