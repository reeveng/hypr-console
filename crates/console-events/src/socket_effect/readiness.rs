//! One-shot Linux readiness for the socket used by the current effect.

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_synchronization::nonpoison::Mutex;
#[cfg(test)]
use console_core_synchronization::nonpoison::unpoison;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;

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
      #[cfg(test)]
      changed: std::sync::Condvar::new(),
    })
  }

  pub(super) async fn wait_for(
    &self,
    socket: &UnixStream,
    interest: EventFlags,
  ) -> io::Result<()> {
    let (_watch, ready) = self.register(socket, interest)?;
    ready
      .await
      .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))
  }

  fn register<'a>(
    &'a self,
    socket: &'a UnixStream,
    direction: EventFlags,
  ) -> io::Result<(Watch<'a>, Deferred<()>)> {
    let mut interest = self.interest.lock();

    match interest.parked.as_ref() {
      Some(_) => return Err(io::Error::from(io::ErrorKind::WouldBlock)),
      None => {}
    }

    let ticket = interest.next.checked_add(1).ok_or(io::ErrorKind::Other)?;
    let (wake, ready) = deferred();
    epoll::add(
      &self.events,
      socket,
      EventData::new_u64(ticket),
      direction | EventFlags::ONESHOT,
    )?;
    interest.next = ticket;
    interest.parked = Some((ticket, wake));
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
    let same = interest
      .parked
      .as_ref()
      .filter(|(pending, _)| *pending == ticket);

    Ok(match same {
      Some(_) => interest.parked.take().map(|(_, wake)| wake),
      None => None,
    })
  }

  #[cfg(test)]
  pub(crate) fn wait_until_reading(
    &self,
    previous: Option<u64>,
    limit: std::time::Duration,
  ) -> io::Result<u64> {
    let current = |interest: &Interest| {
      interest
        .parked
        .as_ref()
        .map(|(ticket, _)| *ticket)
        .filter(|ticket| Some(*ticket) > previous)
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
    let Ok(cancelled) = self.readiness.take(self.ticket);
    drop(cancelled);

    match epoll::delete(&self.readiness.events, self.socket) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("removing socket readiness: {fault}"),
    }
  }
}
