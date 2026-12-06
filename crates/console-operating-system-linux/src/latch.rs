//! Pollable wakeups and cooperative stops for Linux descriptor loops.
//!
//! The nonblocking pipe coalesces wakeups. A byte asks the consumer to inspect
//! what changed, and a full pipe already has a wakeup pending. Closing the
//! writer wakes an interruptible wait with a stop request.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, read};
use rustix::pipe::{PipeFlags, pipe_with};
use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::time::Duration;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;

use crate::Effect;

#[derive(Debug)]
pub struct Latch {
  pub waiting: OwnedFd,
  pub saying: File,
}

pub trait Wakeups {
  fn pipe(&mut self) -> io::Result<Latch>;

  fn drain(&mut self, waiting: &OwnedFd) -> Result<(), Never>;

  fn wait(
    &mut self,
    stopped: BorrowedFd<'_>,
    input: Option<BorrowedFd<'_>>,
    timeout: Option<Duration>,
  ) -> io::Result<Ready>;
}

pub struct LocalWakeups;

impl LocalWakeups {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl Wakeups for LocalWakeups {
  fn pipe(&mut self) -> io::Result<Latch> {
    let (waiting, writer) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
    let saying = File::from(writer);

    Ok(Latch { waiting, saying })
  }

  fn drain(&mut self, waiting: &OwnedFd) -> Result<(), Never> {
    let mut heard = [0_u8; 64];
    let _read_or_already_empty = read(waiting, &mut heard);

    Ok(())
  }

  fn wait(
    &mut self,
    stopped: BorrowedFd<'_>,
    input: Option<BorrowedFd<'_>>,
    timeout: Option<Duration>,
  ) -> io::Result<Ready> {
    wait_local(stopped, input, timeout)
  }
}

#[must_use]
pub fn pipe<Dependency: Wakeups>() -> impl Effect<Latch, io::Error, Dependency> {
  Dependency::pipe
}

#[must_use]
pub fn drain<Dependency: Wakeups>(waiting: &OwnedFd) -> impl Effect<(), Never, Dependency> {
  move |wakeups: &mut Dependency| wakeups.drain(waiting)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
  Elapsed,
  Readable,
  Stopped,
}

#[doc = "A closed writer wakes every poll on the reader. Give stop priority over data."]
#[must_use]
pub fn wait<Dependency: Wakeups>(
  stopped: BorrowedFd<'_>,
  input: Option<BorrowedFd<'_>>,
  timeout: Option<Duration>,
) -> impl Effect<Ready, io::Error, Dependency> {
  move |wakeups: &mut Dependency| wakeups.wait(stopped, input, timeout)
}

fn wait_local(
  stopped: BorrowedFd<'_>,
  input: Option<BorrowedFd<'_>>,
  timeout: Option<Duration>,
) -> io::Result<Ready> {
  let poll_timeout = timeout
    .map(Timespec::try_from)
    .transpose()
    .map_err(io::Error::other)?;
  let stop = PollFd::from_borrowed_fd(stopped, PollFlags::IN);
  let mut watched = [stop.clone()];
  let mut watched_with_input;
  let descriptors = match input {
    None => watched.as_mut_slice(),
    Some(input_signal) => {
      watched_with_input = [stop, PollFd::from_borrowed_fd(input_signal, PollFlags::IN)];
      watched_with_input.as_mut_slice()
    }
  };

  iterate(descriptors, |polled| {
    Ok(match poll(polled, poll_timeout.as_ref()) {
      Ok(0) => Step::Halt(Ok(Ready::Elapsed)),
      Ok(_) => {
        let stop_signal = match polled {
          [signal, ..] => signal,
          [] => {
            return Ok(Step::Halt(Err(io::Error::from(
              io::ErrorKind::InvalidInput,
            ))));
          }
        };

        match stop_signal.revents().is_empty().then_some(()) {
          Some(()) => Step::Halt(Ok(Ready::Readable)),
          None => Step::Halt(Ok(Ready::Stopped)),
        }
      }
      Err(Errno::INTR) => Step::Again(polled),
      Err(fault) => Step::Halt(Err(io::Error::from(fault))),
    })
  })
  .map_err(|Endless| io::Error::from(io::ErrorKind::Interrupted))?
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  #[test]
  fn closing_the_writer_wakes_a_long_retry_wait() -> Result<(), Box<dyn std::error::Error>> {
    use console_program_lifetime::threads::{Exit, Fiber};
    use std::os::fd::AsFd;
    use std::sync::mpsc::sync_channel;

    let Latch { waiting, saying } = LocalWakeups::run(pipe())?;
    let (enter, entered) = sync_channel(1);
    let (finish, finished) = sync_channel(1);
    let mut worker =
      console_program_lifetime::threads::LocalThreads::run(Fiber::start(saying, move || {
        let _recorded = enter.try_send(());
        let waited = LocalWakeups::run(wait(waiting.as_fd(), None, Some(Duration::from_secs(4))));
        let _recorded = finish.try_send(());

        match waited {
          Ok(ready) => Exit::Success(ready),
          Err(fault) => Exit::Failure(console_program_lifetime::threads::Cause::Fail(fault)),
        }
      }))?;
    let budget = Duration::from_secs(2);
    entered.recv_timeout(budget)?;
    let Ok(()) = worker.request_interrupt();
    finished.recv_timeout(budget)?;
    assert!(matches!(worker.join(), Exit::Success(Ready::Stopped)));

    Ok(())
  }

  #[test]
  fn a_byte_written_down_it_is_a_byte_the_loop_can_read() -> Result<(), Box<dyn std::error::Error>>
  {
    let woken = LocalWakeups::run(pipe())?;
    let mut saying = woken.saying;

    saying.write_all(&[1])?;

    assert_eq!(LocalWakeups::run(drain(&woken.waiting)), Ok(()));

    Ok(())
  }

  #[test]
  fn draining_one_no_one_wrote_to_answers_rather_than_waiting_for_a_byte()
  -> Result<(), Box<dyn std::error::Error>> {
    let woken = LocalWakeups::run(pipe())?;

    assert_eq!(LocalWakeups::run(drain(&woken.waiting)), Ok(()));

    Ok(())
  }
}
