//! Linux process lifetimes.
//!
//! A child started with [`alongside`] belongs to its parent. The pre-exec hook
//! installs `PR_SET_PDEATHSIG` so Linux signals it when the spawning thread
//! dies. Dropping the guard kills and reaps the child. A [`Forked`] process
//! adds a dedicated process group and an identity that can be interrupted.
//!
//! [`BoundToParent::kill_and_wait`] queues SIGKILL and polls for reaping.
//! Once the signal is queued, drop checks for exit without extending the
//! deadline. If the kernel has not made the process reapable, the caller still
//! receives the timeout.

#![cfg(target_os = "linux")]
#![feature(process_setsid)]

mod forks;
mod hooks;
mod pipe;
mod stop;
mod unix;

use console_operating_system_linux_interprocess_communication::{latch, unix_stream};
use console_program_lifetime::{Effect, Still, supervision};
use console_waiting::clock::{Clock, LiveClock};
pub use forks::{Forked, ProcessIdentity, forked};
pub use pipe::read_line_until;
pub use stop::{LocalStopControls, StopControls, StopSocket, stop_and_wait};
pub use unix::{Exit, LocalSignals, ProcessHandle, ProcessSignals, signal, terminate_and_wait};

use console_core_never::Never;
use console_core_time::Duration;
use console_program_lifetime::{Children, LocalChildren};
use rustix::process::Pid;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus};

use console_core_processes::commands::{COMMAND_TIMEOUT, kill_and_reap};
use console_program_lifetime::wait::wait_for_exit;

/// Time allowed for a cooperative exit and then for reaping after a forced stop.
#[derive(Debug, Clone, Copy)]
pub struct Shutdown {
  pub grace: Duration,
  pub reap: Duration,
}

pub struct LocalSupervision;

impl LocalSupervision {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl supervision::Supervision for LocalSupervision {
  type Command = Command;
  type Child = BoundToParent;
  type Group = Forked;
  type Error = io::Error;

  fn alongside(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    let Ok(()) = hooks::bind(command);
    let child = command.spawn()?;

    Ok(BoundToParent {
      child,
      cleanup: Cleanup::KillAndReap,
    })
  }

  fn in_group(&mut self, command: &mut Command) -> io::Result<Forked> {
    forks::start_fork(command)
  }
}

#[derive(Debug)]
pub struct BoundToParent {
  child: Child,
  cleanup: Cleanup,
}

#[derive(Debug)]
enum Cleanup {
  KillAndReap,
  ReapIfExited,
}

#[must_use = "this effect does nothing until it is run"]
pub fn alongside() -> impl crate::Effect<BoundToParent, io::Error, Command> {
  |command: &mut Command| LocalSupervision::run(supervision::alongside(command))
}

#[must_use = "this effect does nothing until it is run"]
pub fn start_command_in_own_session() -> impl Effect<(), Never, Command> {
  hooks::detach
}

impl BoundToParent {
  #[must_use = "this effect does nothing until it is run"]
  pub fn exit_descriptor<Dependency: ProcessSignals>(
    &self,
  ) -> impl crate::Effect<OwnedFd, io::Error, Dependency> {
    move |signals: &mut Dependency| {
      signals.descriptor(Pid::from_child(&self.child).as_raw_nonzero())
    }
  }

  pub fn take_stdout(&mut self) -> Result<Option<ChildStdout>, Never> {
    Ok(self.child.stdout.take())
  }

  pub fn take_stdin(&mut self) -> Result<Option<ChildStdin>, Never> {
    Ok(self.child.stdin.take())
  }

  pub fn take_stderr(&mut self) -> Result<Option<ChildStderr>, Never> {
    Ok(self.child.stderr.take())
  }

  pub fn id(&self) -> Result<u32, Never> {
    Ok(self.child.id())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn wait<TimeSource: Clock>(
    &mut self,
  ) -> impl crate::Effect<ExitStatus, io::Error, TimeSource> {
    move |clock: &mut TimeSource| {
      drop(self.child.stdin.take());

      wait_for_exit(&mut self.child, COMMAND_TIMEOUT, Child::try_wait, clock)
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn try_wait<Dependency: Children>(
    &mut self,
  ) -> impl crate::Effect<Option<ExitStatus>, io::Error, Dependency> {
    move |children: &mut Dependency| children.try_wait(&mut self.child)
  }

  /// Request termination and escalate only when the grace period expires.
  #[must_use = "this effect does nothing until it is run"]
  pub fn shutdown<Dependency: ProcessSignals>(
    &mut self,
    policy: Shutdown,
  ) -> impl crate::Effect<ExitStatus, io::Error, Dependency> {
    move |signals: &mut Dependency| {
      let stopped = self.request_exit(policy.grace, signals)?;
      match stopped {
        Some(status) => Ok(status),
        None => {
          console_core_logging::warn!(
            "child {} exceeded its shutdown grace period",
            self.child.id()
          );
          LiveClock::run(self.kill_and_wait(policy.reap))
        }
      }
    }
  }

  /// Send SIGKILL immediately and wait up to the supplied deadline to reap.
  #[must_use = "this effect does nothing until it is run"]
  pub fn kill_and_wait<TimeSource: Clock>(
    &mut self,
    patience: Duration,
  ) -> impl crate::Effect<ExitStatus, io::Error, TimeSource> {
    move |clock: &mut TimeSource| {
      self.child.kill()?;
      self.cleanup = Cleanup::ReapIfExited;

      wait_for_exit(&mut self.child, patience, Child::try_wait, clock)
    }
  }

  /// Ask a service to shut down with SIGTERM and wait for its exit.
  #[must_use = "this effect does nothing until it is run"]
  pub fn terminate_and_wait<Dependency: ProcessSignals>(
    &mut self,
    wait: Duration,
  ) -> impl crate::Effect<ExitStatus, io::Error, Dependency> {
    move |signals: &mut Dependency| {
      let stopped = self.request_exit(wait, signals)?;
      match stopped {
        Some(status) => Ok(status),
        None => unix::termination_timeout(),
      }
    }
  }

  /// Only expiry of the grace period yields no status. A failed operation
  /// must reach the caller even when the OS reports a timeout error.
  fn request_exit(
    &mut self,
    wait: Duration,
    signals: &mut impl ProcessSignals,
  ) -> io::Result<Option<ExitStatus>> {
    let checked = LocalChildren::run(self.try_wait())?;
    match checked {
      Some(status) => return Ok(Some(status)),
      None => {}
    }

    let process = signals.descriptor(Pid::from_child(&self.child).as_raw_nonzero())?;
    let exited = unix::request_exit(process.as_fd(), wait, signals)?;
    match exited {
      Exit::Pending => Ok(None),
      Exit::Exited => {
        let status = LocalChildren::run(self.try_wait())?;
        match status {
          Some(status) => Ok(Some(status)),
          None => Err(io::Error::other("the signaled child was not ready to reap")),
        }
      }
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn still<Dependency: Children>(&mut self) -> impl crate::Effect<Still, Never, Dependency> {
    move |children: &mut Dependency| {
      Ok(match crate::Effect::run(self.try_wait(), children) {
        Ok(None) => Still::Running,
        Ok(Some(_ended)) => Still::Ended,
        Err(_unasked) => Still::Ended,
      })
    }
  }
}

impl Drop for BoundToParent {
  fn drop(&mut self) {
    match self.cleanup {
      Cleanup::KillAndReap => {
        let Ok(()) = kill_and_reap(&mut self.child);
      }
      Cleanup::ReapIfExited => match self.child.try_wait() {
        Ok(_) => {}
        Err(fault) => {
          console_core_logging::warn!("could not reap child {}: {fault}", self.child.id())
        }
      },
    }
  }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
fn process_presence(process: rustix::process::Pid) -> Result<Still, Never> {
  Ok(match rustix::process::test_kill_process(process) {
    Err(rustix::io::Errno::SRCH) => Still::Ended,
    Ok(()) => Still::Running,
    Err(fault) => {
      console_core_logging::trace!("checking the fixture process: {fault}");

      Still::Running
    }
  })
}
