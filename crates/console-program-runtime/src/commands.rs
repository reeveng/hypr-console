//! Command execution with resolution and process operations supplied by a platform.
//!
//! Arguments remain separate values. This module neither looks up a program nor
//! opens a process, assumes a shell, chooses a service, or reads the environment.
//! The same resolver is used for a captured run, an attached run and a launch.
//! Its result is the platform's own executable type, including a native handle.
//! An application launch requests an independent lifetime; a background helper
//! requests no separate application session. The platform arranges child reaping
//! before reporting a successful launch, without needing a later command.

use alloc::string::String;
use alloc::vec::Vec;

use console_core_never::Never;
use console_program_contract::{Answer, Command, Executable, ExitStatus};

use crate::Effect;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation<Executable> {
  pub program: Executable,
  pub arguments: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
  Capture,
  Inherit,
  Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Streams {
  pub stdout: Stream,
  pub stderr: Stream,
}

impl Streams {
  pub const CAPTURE: Self = Self {
    stdout: Stream::Capture,
    stderr: Stream::Inherit,
  };
  pub const COLLECT: Self = Self {
    stdout: Stream::Capture,
    stderr: Stream::Capture,
  };
  pub const INHERIT: Self = Self {
    stdout: Stream::Inherit,
    stderr: Stream::Inherit,
  };
  pub const QUIET: Self = Self {
    stdout: Stream::Discard,
    stderr: Stream::Discard,
  };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
  pub output: String,
  pub error_output: String,
  pub status: ExitStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
  Application,
  Background,
}

pub trait Reporter {
  fn line(&mut self, line: &str) -> Result<(), Never>;
}

pub type Report<'a> = &'a mut dyn Reporter;

pub trait Platform {
  type Executable;
  type Error;

  #[doc = "Supply the platform executable for this command before attempting to start it."]
  fn resolve(&mut self, executable: Executable) -> Result<Self::Executable, Self::Error>;

  fn run(
    &mut self,
    invocation: &Invocation<Self::Executable>,
    streams: Streams,
    report: Option<Report<'_>>,
  ) -> Result<Completion, Self::Error>;

  fn spawn(
    &mut self,
    invocation: &Invocation<Self::Executable>,
    streams: Streams,
    launch: Launch,
  ) -> Result<(), Self::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn resolve<CommandPlatform: Platform>(
  command: &Command,
) -> impl Effect<Invocation<CommandPlatform::Executable>, CommandPlatform::Error, CommandPlatform>
{
  move |platform: &mut CommandPlatform| {
    let program = platform.resolve(command.program)?;

    Ok(Invocation {
      program,
      arguments: command.arguments.clone(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<CommandPlatform: Platform>(
  command: &Command,
  streams: Streams,
) -> impl Effect<Answer, CommandPlatform::Error, CommandPlatform> {
  run_reporting(command, streams, None)
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_reporting<CommandPlatform: Platform>(
  command: &Command,
  streams: Streams,
  report: Option<Report<'_>>,
) -> impl Effect<Answer, CommandPlatform::Error, CommandPlatform> {
  move |platform: &mut CommandPlatform| {
    let invocation = resolve(command).run(platform)?;
    let completion = run_invocation(&invocation, streams, report).run(platform)?;

    Ok(Answer {
      job: None,
      command: command.clone(),
      output: completion.output,
      error_output: completion.error_output,
      status: completion.status,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_invocation<CommandPlatform: Platform>(
  invocation: &Invocation<CommandPlatform::Executable>,
  streams: Streams,
  report: Option<Report<'_>>,
) -> impl Effect<Completion, CommandPlatform::Error, CommandPlatform> {
  move |platform: &mut CommandPlatform| platform.run(invocation, streams, report)
}

#[must_use = "this effect does nothing until it is run"]
pub fn spawn<CommandPlatform: Platform>(
  command: &Command,
  streams: Streams,
  launch: Launch,
) -> impl Effect<(), CommandPlatform::Error, CommandPlatform> {
  move |platform: &mut CommandPlatform| {
    let invocation = resolve(command).run(platform)?;

    spawn_invocation(&invocation, streams, launch).run(platform)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn spawn_invocation<CommandPlatform: Platform>(
  invocation: &Invocation<CommandPlatform::Executable>,
  streams: Streams,
  launch: Launch,
) -> impl Effect<(), CommandPlatform::Error, CommandPlatform> {
  move |platform: &mut CommandPlatform| platform.spawn(invocation, streams, launch)
}
