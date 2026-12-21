//! One-shot Linux readiness for the socket used by the current effect.

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
#[cfg(test)]
use console_core_synchronization::nonpoison::unpoison;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};

use console_core_effect::async_effect::{Completer, Deferred, deferred};
use console_operating_system_linux::latch::{self, Ready};
use rustix::event::Timespec;
use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use rustix::io::Errno;

const FINISHED: u64 = 0;

#[derive(Default)]
struct Interest {
  next: u64,
  parked: Option<(u64, Completer<()>)>,
}

pub(crate) struct Readiness {
  events: OwnedFd,
  interest: Mutex<Interest>,
  #[doc = "The watch publishes its ticket after epoll removal. Only the next registration reclaims an abandoned weak reply sender."]
  retired: AtomicU64,
  #[cfg(test)]
  changed: std::sync::Condvar,
}

pub(super) enum Ended {
  Stopped,
  Finished,
}

impl Readiness {
  pub(crate) fn new() -> io::Result<Self> {
    let events = epoll::create(CreateFlags::CLOEXEC)?;
    Ok(Self {
      events,
      interest: Mutex::new(Interest::default()),
      retired: AtomicU64::new(FINISHED),
      #[cfg(test)]
      changed: std::sync::Condvar::new(),
    })
  }

  pub(super) async fn wait_for(
    &self,
    socket: &UnixStream,
    interest: EventFlags,
  ) -> io::Result<()> {
    let (watch, ready) = self.register(socket, interest)?;
    let result = ready.await;
    drop(watch);

    result.ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))
  }

  fn register<'a>(
    &'a self,
    socket: &'a UnixStream,
    direction: EventFlags,
  ) -> io::Result<(Watch<'a>, Deferred<()>)> {
    let mut interest = self.interest.lock();

    let retired = self.retired.load(Ordering::SeqCst);
    let next = (interest.next == retired)
      .then_some(interest.next)
      .ok_or(io::ErrorKind::WouldBlock)?;
    let ticket = next.checked_add(1).ok_or(io::ErrorKind::Other)?;
    let (wake, ready) = deferred();
    epoll::add(
      &self.events,
      socket,
      EventData::new_u64(ticket),
      direction | EventFlags::ONESHOT,
    )?;
    interest.next = ticket;
    let previous = interest.parked.replace((ticket, wake));
    drop(interest);
    drop(previous);
    #[cfg(test)]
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
    epoll::add(
      &self.events,
      done,
      EventData::new_u64(FINISHED),
      EventFlags::IN | EventFlags::ONESHOT,
    )?;
    let empty = Event {
      flags: EventFlags::empty(),
      data: EventData::new_u64(FINISHED),
    };
    let ended = iterate([empty; 2], |mut events| {
      let readable = match latch::LocalWakeups::run(latch::wait(
        stop.as_fd(),
        Some(self.events.as_fd()),
        None,
      )) {
        Ok(readable) => readable,
        Err(fault) => return Ok(Step::Halt(Err(fault))),
      };

      match readable {
        Ready::Stopped => return Ok(Step::Halt(Ok(Ended::Stopped))),
        Ready::Elapsed | Ready::Readable => {}
      }

      #[cfg_attr(
        dylint_lib = "explicit051_no_machine_width",
        expect(
          explicit051_no_machine_width,
          reason = "epoll returns a count for this two-slot buffer and the slice boundary consumes it immediately"
        )
      )]
      let received = match epoll::wait(
        &self.events,
        events.as_mut_slice(),
        Some(&Timespec::default()),
      ) {
        Ok(count) => count,
        Err(Errno::INTR) => return Ok(Step::Again(events)),
        Err(fault) => return Ok(Step::Halt(Err(io::Error::from(fault)))),
      };

      for event in events.get(..received).into_iter().flatten() {
        let ticket = event.data.u64();

        match ticket {
          FINISHED => return Ok(Step::Halt(Ok(Ended::Finished))),
          pending => {
            let Ok(waiter) = self.take(pending);

            match waiter {
              Some(wake) => wake.complete(()),
              None => {}
            }
          }
        }
      }

      Ok(Step::Again(events))
    });

    match ended {
      Ok(outcome) => outcome,
      Err(fault) => Err(io::Error::other(fault)),
    }
  }

  fn take(&self, ticket: u64) -> Result<Option<Completer<()>>, Never> {
    let mut interest = self.interest.lock();
    let retired = self.retired.load(Ordering::SeqCst);
    let completed = interest
      .parked
      .take_if(|(pending, _)| *pending == ticket && ticket != retired);

    Ok(completed.map(|(_, wake)| wake))
  }

  #[cfg(test)]
  pub(crate) fn wait_until_reading(
    &self,
    previous: Option<u64>,
    limit: console_core_time::Duration,
  ) -> io::Result<u64> {
    let current = |interest: &Interest| {
      interest
        .parked
        .as_ref()
        .map(|(ticket, _)| *ticket)
        .filter(|ticket| {
          Some(*ticket) > previous && *ticket != self.retired.load(Ordering::SeqCst)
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
    match epoll::delete(&self.readiness.events, self.socket) {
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
    let (watch, reply) = readiness.register(&socket, EventFlags::IN)?;
    let first = watch.ticket;
    let driver = readiness.interest.lock();
    drop(reply);
    drop(watch);
    drop(driver);

    let (next, _pending) = readiness.register(&socket, EventFlags::IN)?;
    let Ok(late) = readiness.take(first);
    assert!(late.is_none());
    let Ok(current) = readiness.take(next.ticket);
    assert!(current.is_some());

    Ok(())
  }
}
