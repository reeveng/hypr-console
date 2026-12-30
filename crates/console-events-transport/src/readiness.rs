//! One-shot Linux readiness for the socket used by the current effect.

#[cfg(any(test, feature = "test-support"))]
use console_core_iteration::RejectSome;
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
#[cfg(any(test, feature = "test-support"))]
use console_core_synchronization::nonpoison::unpoison;
use console_operating_system_descriptors::{IoCondition, classify_io};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};

use console_core_effect::async_effect::{Completer, Deferred, deferred};
use console_operating_system::latch::{self, Ready};
use console_operating_system_descriptors::registrations::{Direction, Registrations};

const FINISHED: u64 = 0;

#[derive(Default)]
struct Interest {
  next: u64,
  parked: Option<(u64, Completer<()>)>,
}

pub struct Readiness {
  events: Registrations,
  interest: Mutex<Interest>,
  #[doc = "The watch publishes its ticket after epoll removal. Only the next registration reclaims an abandoned weak reply sender."]
  retired: AtomicU64,
  #[cfg(any(test, feature = "test-support"))]
  changed: std::sync::Condvar,
}

pub(super) enum Ended {
  Stopped,
  Finished,
}

impl Readiness {
  pub fn new() -> io::Result<Self> {
    let events = Registrations::new()?;
    Ok(Self {
      events,
      interest: Mutex::new(Interest::default()),
      retired: AtomicU64::new(FINISHED),
      #[cfg(any(test, feature = "test-support"))]
      changed: std::sync::Condvar::new(),
    })
  }

  pub(super) async fn wait_for(
    &self,
    socket: &UnixStream,
    interest: Direction,
  ) -> io::Result<()> {
    let (watch, ready) = self.register(socket, interest)?;
    let result = ready.await;
    drop(watch);

    result.ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))
  }

  fn register<'a>(
    &'a self,
    socket: &'a UnixStream,
    direction: Direction,
  ) -> io::Result<(Watch<'a>, Deferred<()>)> {
    let mut interest = self.interest.lock();

    let retired = self.retired.load(Ordering::SeqCst);
    let next = (interest.next == retired)
      .then_some(interest.next)
      .ok_or(io::ErrorKind::WouldBlock)?;
    let ticket = next.checked_add(1).ok_or(io::ErrorKind::Other)?;
    let Ok((wake, ready)) = deferred();
    self.events.subscribe(socket, ticket, direction)?;
    interest.next = ticket;
    let previous = interest.parked.replace((ticket, wake));
    drop(interest);
    drop(previous);
    #[cfg(any(test, feature = "test-support"))]
    self.changed.notify_all();

    Ok((
      Watch {
        readiness: self,
        socket,
        ticket,
      },
      ready,
    ))
  }

  pub(super) fn wait(&self, stop: &OwnedFd, done: &OwnedFd) -> io::Result<Ended> {
    self.events.subscribe(done, FINISHED, Direction::Read)?;
    let ended = iterate((), |()| {
      match latch::LocalWakeups::run(latch::wait(stop.as_fd(), Some(self.events.as_fd()), None)) {
        Ok(Ready::Stopped) => Ok(Step::Halt(Ok(Ended::Stopped))),
        Ok(Ready::Elapsed | Ready::Readable) => self.dispatch_pending(),
        Err(fault) => Ok(Step::Halt(Err(fault))),
      }
    });

    let outcome = ended.map_err(io::Error::other)?;
    outcome
  }

  fn dispatch_pending(&self) -> Result<Step<(), io::Result<Ended>>, Never> {
    match classify_io(self.events.pending()) {
      Ok(tickets) => self.dispatch(tickets),
      Err((IoCondition::Interrupted, _interrupted)) => Ok(Step::Again(())),
      Err((_condition, fault)) => Ok(Step::Halt(Err(fault))),
    }
  }

  fn dispatch(
    &self,
    tickets: impl Iterator<Item = u64>,
  ) -> Result<Step<(), io::Result<Ended>>, Never> {
    for ticket in tickets {
      match ticket {
        FINISHED => return Ok(Step::Halt(Ok(Ended::Finished))),
        pending => {
          let Ok(waiter) = self.take(pending);

          match waiter {
            Some(wake) => {
              let Ok(()) = wake.send(());
            }
            None => {}
          }
        }
      }
    }

    Ok(Step::Again(()))
  }

  fn take(&self, ticket: u64) -> Result<Option<Completer<()>>, Never> {
    let mut interest = self.interest.lock();
    let retired = self.retired.load(Ordering::SeqCst);
    let completed = interest
      .parked
      .take_if(|(pending, _)| (*pending, ticket != retired) == (ticket, true));

    Ok(completed.map(|(_, wake)| wake))
  }

  #[cfg(any(test, feature = "test-support"))]
  pub fn wait_until_reading(
    &self,
    previous: Option<u64>,
    limit: console_core_time::Duration,
  ) -> io::Result<u64> {
    let current = |interest: &Interest| {
      interest
        .parked
        .as_ref()
        .map(|(ticket, _)| *ticket)
        .reject(|ticket| match Some(*ticket).cmp(&previous) {
          std::cmp::Ordering::Less | std::cmp::Ordering::Equal => true,
          std::cmp::Ordering::Greater => *ticket == self.retired.load(Ordering::SeqCst),
        })
    };
    let waiting = self
      .changed
      .wait_timeout_while(self.interest.lock(), limit, |interest| {
        current(interest).is_none()
      });
    let (interest, _) = unpoison(waiting);
    current(&interest).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
  }
}

struct Watch<'a> {
  readiness: &'a Readiness,
  socket: &'a UnixStream,
  ticket: u64,
}

impl Drop for Watch<'_> {
  fn drop(&mut self) {
    match self.readiness.events.remove(self.socket) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("removing socket readiness: {fault}"),
    }

    self.readiness.retired.store(self.ticket, Ordering::SeqCst);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn cancellation_retires_the_ticket_even_while_the_driver_holds_interest() -> io::Result<()> {
    let (socket, _peer) = UnixStream::pair()?;
    let readiness = Readiness::new()?;
    let (watch, reply) = readiness.register(&socket, Direction::Read)?;
    let first = watch.ticket;
    let driver = readiness.interest.lock();
    drop(reply);
    drop(watch);
    drop(driver);

    let (next, _pending) = readiness.register(&socket, Direction::Read)?;
    let Ok(late) = readiness.take(first);
    assert!(late.is_none());
    let Ok(current) = readiness.take(next.ticket);
    assert!(current.is_some());

    Ok(())
  }
}
