//! Pollable wakeups and cooperative stops for Linux descriptor loops.
//!
//! The nonblocking pipe coalesces wakeups. A byte asks the consumer to inspect
//! what changed, and a full pipe already has a wakeup pending. Closing the
//! writer wakes an interruptible wait with a stop request.

use console_core_time::Duration;
use console_operating_system_descriptors::notification_pipe;
use console_operating_system_descriptors::{
  Conditions, IoCondition, Readiness, WatchSource, classify_io, wait_sources,
};
use rustix::io::{Errno, read, write};
use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};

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
    effect.provide(Self).run(&mut ())
  }
}

impl Wakeups for LocalWakeups {
  fn pipe(&mut self) -> io::Result<Latch> {
    let (waiting, writer) = notification_pipe()?;
    let saying = File::from(OwnedFd::from(writer));

    Ok(Latch {
      waiting: OwnedFd::from(waiting),
      saying,
    })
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

#[must_use = "this effect does nothing until it is run"]
pub fn pipe<Dependency: Wakeups>() -> impl Effect<Latch, io::Error, Dependency> {
  Dependency::pipe
}

#[must_use = "this effect does nothing until it is run"]
pub fn drain<Dependency: Wakeups>(waiting: &OwnedFd) -> impl Effect<(), Never, Dependency> {
  move |wakeups: &mut Dependency| wakeups.drain(waiting)
}

#[must_use = "this effect does nothing until it is run"]
pub fn duplicate_writer<'writer>() -> impl Effect<File, io::Error, &'writer File> {
  |writer: &mut &'writer File| writer.try_clone()
}

#[must_use = "this effect does nothing until it is run"]
pub fn signal<'writer>() -> impl Effect<(), io::Error, &'writer File> {
  |writer: &mut &'writer File| {
    let _written = write(*writer, &[1])?;

    Ok(())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notification {
  Active,
  Closed,
}

#[doc = "Write a wakeup, accepting a full pipe or an interruption and reporting a closed reader."]
#[must_use = "this effect does nothing until it is run"]
pub fn offer<'writer>() -> impl Effect<Notification, io::Error, &'writer File> {
  |writer: &mut &'writer File| match write(*writer, &[1]) {
    Ok(_) | Err(Errno::AGAIN | Errno::INTR) => Ok(Notification::Active),
    Err(Errno::PIPE) => Ok(Notification::Closed),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

#[doc = "Read into a nonempty buffer, reporting a closed writer separately from an empty pipe."]
#[must_use = "this effect does nothing until it is run"]
pub fn notification<'descriptor>(
  buffer: &mut [u8],
) -> impl Effect<Notification, io::Error, &'descriptor OwnedFd> {
  move |source: &mut &'descriptor OwnedFd| match read(*source, buffer) {
    Ok(0) => Ok(Notification::Closed),
    Ok(_) | Err(Errno::AGAIN | Errno::INTR) => Ok(Notification::Active),
    Err(fault) => Err(io::Error::from(fault)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Idle,
  Signaled,
}

#[doc = "Drain a nonblocking notification descriptor and report whether it held data."]
#[must_use = "this effect does nothing until it is run"]
pub fn drain_pending<'descriptor>() -> impl Effect<Activity, Never, &'descriptor OwnedFd> {
  |source: &mut &'descriptor OwnedFd| {
    let drained = iterate(([0_u8; 4096], Activity::Idle), |(mut room, activity)| {
      Ok(match read(*source, &mut room) {
        Ok(0) | Err(Errno::AGAIN | Errno::INTR) => Step::Halt(activity),
        Ok(_bytes) => Step::Again((room, Activity::Signaled)),
        Err(fault) => {
          console_core_logging::debug!("draining a notification descriptor: {fault}");

          Step::Halt(activity)
        }
      })
    });

    Ok(match drained {
      Ok(activity) => activity,
      Err(_endless) => Activity::Idle,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
  Elapsed,
  Readable,
  Stopped,
}

#[doc = "A closed writer wakes every poll on the reader. Give stop priority over data."]
#[must_use = "this effect does nothing until it is run"]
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
  let stop = WatchSource::from((stopped, Conditions::READABLE));
  let mut watched = [stop.clone()];
  let mut watched_with_input;
  let descriptors = match input {
    None => watched.as_mut_slice(),
    Some(input_signal) => {
      watched_with_input = [
        stop,
        WatchSource::from((input_signal, Conditions::READABLE)),
      ];
      watched_with_input.as_mut_slice()
    }
  };

  iterate(descriptors, |polled| {
    Ok(match classify_io(wait_sources(polled, timeout.as_ref())) {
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

        match Readiness::from(stop_signal.observed) {
          Readiness::Idle => Step::Halt(Ok(Ready::Readable)),
          Readiness::Ready(_) => Step::Halt(Ok(Ready::Stopped)),
        }
      }
      Err((IoCondition::Interrupted, _)) => Step::Again(polled),
      Err((_, fault)) => Step::Halt(Err(fault)),
    })
  })
  .map_err(|Endless| io::Error::from(io::ErrorKind::Interrupted))?
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::run_shared;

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
    let another_writer = run_shared(duplicate_writer(), &woken.saying)?;
    run_shared(signal(), &another_writer)?;

    assert_eq!(
      run_shared(drain_pending(), &woken.waiting),
      Ok(Activity::Signaled)
    );
    assert_eq!(
      run_shared(drain_pending(), &woken.waiting),
      Ok(Activity::Idle)
    );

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
