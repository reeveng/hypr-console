//! Linux process lifetimes.
//!
//! A child started with [`alongside`] belongs to its parent. The pre-exec hook
//! installs `PR_SET_PDEATHSIG` so Linux signals it when the spawning thread
//! dies. Dropping the guard kills and reaps the child. A [`Forked`] process
//! adds a dedicated process group and an identity that can be interrupted.
//! Transient systemd scopes can manage a full desktop run across process groups.
//! See [`crate::systemd`] for the user manager integration.
//!
//! [`BoundToParent::terminate_within`] queues SIGKILL and polls for reaping.
//! Once the signal is queued, drop checks for exit without extending the
//! deadline. If the kernel has not made the process reapable, the caller still
//! receives the timeout.

mod forks;
pub(crate) mod hooks;
mod pipe;
mod stop;
mod unix;

pub use console_core_processes::pipe::{
  LocalPipes, PipeReady, PipeService, TimedPipe, TimedReadPipe, TimedReader,
};
pub(crate) use forks::ForkCancellation;
pub use forks::{Forked, ProcessIdentity, forked};
pub use pipe::read_line_until;
pub use stop::{LocalStopControls, StopControls, StopSocket, stop_and_wait};
pub use unix::{LocalSignals, ProcessSignals, interrupt_and_wait, signal};

use console_core_never::Never;
use console_program_lifetime::Still;
pub use console_program_lifetime::{Children, LocalChildren};
use rustix::process::{Pid, Signal};
use std::io;
use std::os::fd::AsFd;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus};
use std::time::Duration;

use console_waiting::clock::Clock;
pub use console_waiting::clock::{LiveClock, SystemMonotonicClock};

pub(crate) use console_core_processes::commands::{COMMAND_TIMEOUT, kill_and_reap};
pub(crate) use console_program_lifetime::wait::wait_for_exit;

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

#[must_use]
pub fn alongside() -> impl crate::Effect<BoundToParent, io::Error, Command> {
  |command: &mut Command| {
    let Ok(()) = hooks::bind(command);
    let child = command.spawn()?;

    Ok(BoundToParent {
      child,
      cleanup: Cleanup::KillAndReap,
    })
  }
}

impl BoundToParent {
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

  #[must_use]
  pub fn wait<TimeSource: Clock>(
    &mut self,
  ) -> impl crate::Effect<ExitStatus, io::Error, TimeSource> {
    move |clock: &mut TimeSource| {
      drop(self.child.stdin.take());

      wait_for_exit(&mut self.child, COMMAND_TIMEOUT, Child::try_wait, clock)
    }
  }

  #[must_use]
  pub fn try_wait<Dependency: Children>(
    &mut self,
  ) -> impl crate::Effect<Option<ExitStatus>, io::Error, Dependency> {
    move |children: &mut Dependency| children.try_wait(&mut self.child)
  }

  #[must_use]
  pub fn terminate_within<TimeSource: Clock>(
    &mut self,
    patience: Duration,
  ) -> impl crate::Effect<ExitStatus, io::Error, TimeSource> {
    move |clock: &mut TimeSource| {
      self.child.kill()?;
      self.cleanup = Cleanup::ReapIfExited;

      wait_for_exit(&mut self.child, patience, Child::try_wait, clock)
    }
  }

  #[must_use]
  pub fn interrupt_and_wait<Dependency: ProcessSignals>(
    &mut self,
    signal: Signal,
    wait: Duration,
  ) -> impl crate::Effect<ExitStatus, io::Error, Dependency> {
    move |signals: &mut Dependency| {
      let checked_value = LocalChildren::run(self.try_wait())?;

      match checked_value {
        Some(status) => return Ok(status),
        None => {}
      }

      let process = signals.descriptor(Pid::from_child(&self.child))?;
      crate::Effect::run(interrupt_and_wait(process.as_fd(), signal, wait), signals)?;
      let status = LocalChildren::run(self.try_wait())?;

      status.ok_or_else(|| io::Error::other("the signaled child was not ready to reap"))
    }
  }

  #[must_use]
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
