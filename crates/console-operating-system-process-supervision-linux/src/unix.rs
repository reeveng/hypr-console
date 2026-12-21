//! Linux process signals and waiting on pidfds.

use console_core_time::Duration;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

use console_core_never::Never;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process, pidfd_open, pidfd_send_signal};

use crate::Effect;

pub trait ProcessSignals {
  fn descriptor(&mut self, process: Pid) -> rustix::io::Result<OwnedFd>;

  fn inode(&mut self, process: BorrowedFd<'_>) -> rustix::io::Result<u64>;

  fn send(&mut self, process: BorrowedFd<'_>, signal: Signal) -> rustix::io::Result<()>;

  fn send_to_process(&mut self, process: Pid, signal: Signal) -> rustix::io::Result<()>;

  fn wait_for_exit(&mut self, process: BorrowedFd<'_>, timeout: &Timespec) -> io::Result<Exit>;
}

pub enum Exit {
  Exited,
  Pending,
}

pub struct LocalSignals;

impl LocalSignals {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl ProcessSignals for LocalSignals {
  fn descriptor(&mut self, process: Pid) -> rustix::io::Result<OwnedFd> {
    pidfd_open(process, PidfdFlags::empty())
  }

  fn inode(&mut self, process: BorrowedFd<'_>) -> rustix::io::Result<u64> {
    rustix::fs::fstat(process).map(|metadata| metadata.st_ino)
  }

  fn send(&mut self, process: BorrowedFd<'_>, signal: Signal) -> rustix::io::Result<()> {
    pidfd_send_signal(process, signal)
  }

  fn send_to_process(&mut self, process: Pid, signal: Signal) -> rustix::io::Result<()> {
    kill_process(process, signal)
  }

  fn wait_for_exit(&mut self, process: BorrowedFd<'_>, timeout: &Timespec) -> io::Result<Exit> {
    poll_exit(process, timeout).map_err(io::Error::from)
  }
}

pub(super) fn poll_exit(process: BorrowedFd<'_>, timeout: &Timespec) -> rustix::io::Result<Exit> {
  let mut watched = [PollFd::from_borrowed_fd(process, PollFlags::IN)];
  let _ready = poll(&mut watched, Some(timeout))?;
  let [event] = watched;

  Ok(
    match (event.revents() & (PollFlags::IN | PollFlags::HUP)).bits() {
      0 => Exit::Pending,
      _ => Exit::Exited,
    },
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn signal<Dependency: ProcessSignals>(
  process: i32,
  signal: Signal,
) -> impl Effect<(), Never, Dependency> {
  move |signals: &mut Dependency| {
    match Pid::from_raw(process) {
      Some(pid) => match signals.send_to_process(pid, signal) {
        Ok(()) => {}
        Err(fault) => console_core_logging::debug!("could not signal process {process}: {fault}"),
      },
      None => {}
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn interrupt_and_wait<Dependency: ProcessSignals>(
  process: BorrowedFd<'_>,
  signal: Signal,
  wait: Duration,
) -> impl Effect<(), io::Error, Dependency> {
  move |signals: &mut Dependency| {
    let timeout = Timespec::try_from(wait).map_err(io::Error::other)?;

    match signals.send(process, signal) {
      Ok(()) => {}
      Err(Errno::SRCH) => return Ok(()),
      Err(error) => return Err(io::Error::from(error)),
    }

    let exited = signals.wait_for_exit(process, &timeout)?;

    match exited {
      Exit::Exited => Ok(()),
      Exit::Pending => Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "process did not exit after interruption",
      )),
    }
  }
}
