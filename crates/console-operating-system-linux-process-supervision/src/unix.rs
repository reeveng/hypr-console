//! Linux process signals and waiting on pidfds.

use console_core_iteration::{Step, iterate};
use console_core_time::{Duration, DurationArithmetic};
use console_waiting::clock::{Clock, LiveClock};
use std::io;
use std::num::NonZeroI32;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use console_core_never::Never;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process, pidfd_open, pidfd_send_signal};

use crate::Effect;
use console_program_lifetime::{Insistence, Reached};

fn native_signal(insistence: Insistence) -> Signal {
  match insistence {
    Insistence::Ask => Signal::TERM,
    Insistence::Insist => Signal::KILL,
  }
}

pub trait ProcessSignals {
  fn descriptor(&mut self, process: NonZeroI32) -> io::Result<OwnedFd>;

  fn inode(&mut self, process: BorrowedFd<'_>) -> io::Result<u64>;

  fn send(&mut self, process: BorrowedFd<'_>, insistence: Insistence) -> io::Result<()>;

  fn wait_for_exit(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<Exit>;
}

pub enum Exit {
  Exited,
  Pending,
}

/// A single process pinned across waits, even if its number is reused.
pub struct ProcessHandle {
  pub(super) number: NonZeroI32,
  pub(super) descriptor: OwnedFd,
}

impl ProcessHandle {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open<Dependency: ProcessSignals>(
    number: i32,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |signals: &mut Dependency| {
      let number = NonZeroI32::new(number).ok_or(io::ErrorKind::InvalidInput)?;
      let descriptor = signals.descriptor(number)?;
      Ok(Self { number, descriptor })
    }
  }

  pub fn number(&self) -> Result<i32, Never> {
    Ok(self.number.get())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn interrupt<Dependency: ProcessSignals>(
    &self,
    insistence: Insistence,
  ) -> impl Effect<Reached, Never, Dependency> {
    move |signals: &mut Dependency| {
      Ok(match signals.send(self.descriptor.as_fd(), insistence) {
        Ok(()) => Reached::Yes,
        Err(fault) => {
          console_core_logging::debug!("could not signal process {}: {fault}", self.number);
          Reached::Gone
        }
      })
    }
  }
}

pub struct LocalSignals;

impl LocalSignals {
  pub fn kill_if_present(&mut self, process: BorrowedFd<'_>) -> io::Result<()> {
    match self.send(process, Insistence::Insist) {
      Ok(()) => Ok(()),
      Err(fault) if Errno::from_io_error(&fault) == Some(Errno::SRCH) => Ok(()),
      Err(fault) => Err(fault),
    }
  }

  pub fn interrupt_current(insistence: Insistence) -> io::Result<()> {
    Ok(kill_process(
      rustix::process::getpid(),
      native_signal(insistence),
    )?)
  }

  pub fn interrupted_by(status: std::process::ExitStatus, insistence: Insistence) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(native_signal(insistence).as_raw())
  }

  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

fn native_pid(process: NonZeroI32) -> io::Result<Pid> {
  process
    .get()
    .is_positive()
    .then(|| Pid::from_raw(process.get()))
    .flatten()
    .ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

impl ProcessSignals for LocalSignals {
  fn descriptor(&mut self, process: NonZeroI32) -> io::Result<OwnedFd> {
    Ok(pidfd_open(native_pid(process)?, PidfdFlags::empty())?)
  }

  fn inode(&mut self, process: BorrowedFd<'_>) -> io::Result<u64> {
    Ok(rustix::fs::fstat(process)?.st_ino)
  }

  fn send(&mut self, process: BorrowedFd<'_>, insistence: Insistence) -> io::Result<()> {
    Ok(pidfd_send_signal(process, native_signal(insistence))?)
  }

  fn wait_for_exit(&mut self, process: BorrowedFd<'_>, wait: Duration) -> io::Result<Exit> {
    let Ok(clock) = LiveClock::started();
    wait_with_deadline(wait, &clock, |remaining| poll_exit(process, remaining))
  }
}

fn wait_with_deadline(
  budget: Duration,
  clock: &impl Clock,
  observe: impl Fn(Duration) -> io::Result<Exit>,
) -> io::Result<Exit> {
  iterate(budget, |remaining| {
    Ok(match observe(remaining) {
      Err(fault) if fault.kind() == io::ErrorKind::Interrupted => {
        let Ok(elapsed) = clock.elapsed();
        match budget.within_limits_subtract(elapsed) {
          Duration::ZERO => Step::Halt(Ok(Exit::Pending)),
          left => Step::Again(left),
        }
      }
      result => Step::Halt(result),
    })
  })
  .map_err(io::Error::other)?
}

fn poll_exit(process: BorrowedFd<'_>, wait: Duration) -> io::Result<Exit> {
  let timeout = Timespec::try_from(wait).map_err(io::Error::other)?;
  let mut watched = [PollFd::from_borrowed_fd(process, PollFlags::IN)];
  let ready = poll(&mut watched, Some(&timeout))?;
  let [event] = watched;

  match ready {
    0 => Ok(Exit::Pending),
    _ => match event.revents().intersects(PollFlags::IN | PollFlags::HUP) {
      true => Ok(Exit::Exited),
      false => Err(io::Error::other("unexpected process descriptor event")),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn signal<Dependency: ProcessSignals>(
  process: i32,
  insistence: Insistence,
) -> impl Effect<(), Never, Dependency> {
  move |signals: &mut Dependency| {
    match crate::Effect::run(ProcessHandle::open(process), signals) {
      Ok(handle) => {
        let Ok(_reached) = crate::Effect::run(handle.interrupt(insistence), signals);
      }
      Err(fault) => console_core_logging::debug!("could not open process {process}: {fault}"),
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn terminate_and_wait<Dependency: ProcessSignals>(
  process: BorrowedFd<'_>,
  wait: Duration,
) -> impl Effect<(), io::Error, Dependency> {
  move |signals: &mut Dependency| {
    let exited = request_exit(process, wait, signals)?;
    match exited {
      Exit::Exited => Ok(()),
      Exit::Pending => termination_timeout(),
    }
  }
}

pub(super) fn request_exit(
  process: BorrowedFd<'_>,
  wait: Duration,
  signals: &mut impl ProcessSignals,
) -> io::Result<Exit> {
  match signals.send(process, Insistence::Ask) {
    Ok(()) => signals.wait_for_exit(process, wait),
    Err(fault) if Errno::from_io_error(&fault) == Some(Errno::SRCH) => Ok(Exit::Exited),
    Err(fault) => Err(fault),
  }
}

pub(super) fn termination_timeout<Value>() -> io::Result<Value> {
  Err(io::Error::new(
    io::ErrorKind::TimedOut,
    "process did not exit after requesting termination",
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_waiting::clock::TestClock;

  #[test]
  fn an_interrupted_poll_only_retries_for_the_remaining_time() -> io::Result<()> {
    let mut clock = TestClock::default();
    let Ok(()) = clock.adjust(Duration::from_millis(4));
    let budget = Duration::from_millis(10);
    let calls = std::cell::Cell::new(0);
    let exit = wait_with_deadline(budget, &clock, |remaining| match calls.replace(1) {
      0 => {
        assert_eq!(remaining, budget);
        Err(io::ErrorKind::Interrupted.into())
      }
      _ => {
        assert_eq!(remaining, Duration::from_millis(6));
        Ok(Exit::Exited)
      }
    })?;
    assert!(matches!(exit, Exit::Exited));
    Ok(())
  }

  #[test]
  fn an_interruption_at_the_deadline_ends_the_wait() -> io::Result<()> {
    let mut clock = TestClock::default();
    let budget = Duration::from_millis(10);
    let Ok(()) = clock.adjust(budget);
    let exit = wait_with_deadline(budget, &clock, |_| Err(io::ErrorKind::Interrupted.into()))?;
    assert!(matches!(exit, Exit::Pending));
    Ok(())
  }
}
