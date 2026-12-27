//! One-shot readiness subscriptions. The driver owns ticket allocation and cancellation.

use rustix::event::Timespec;
use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

#[derive(Clone, Copy)]
pub enum Direction {
  Read,
  Write,
}

pub struct Registrations(OwnedFd);

impl AsFd for Registrations {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.0.as_fd()
  }
}

impl Registrations {
  pub fn new() -> io::Result<Self> {
    Ok(Self({
      let checked_value = epoll::create(CreateFlags::CLOEXEC)?;
      checked_value
    }))
  }

  pub fn subscribe(
    &self,
    source: impl AsFd,
    ticket: u64,
    direction: Direction,
  ) -> io::Result<()> {
    let interest = match direction {
      Direction::Read => EventFlags::IN,
      Direction::Write => EventFlags::OUT,
    };
    let checked_value = epoll::add(
      &self.0,
      source,
      EventData::new_u64(ticket),
      interest | EventFlags::ONESHOT,
    )?;
    Ok(checked_value)
  }

  pub fn remove(&self, source: impl AsFd) -> io::Result<()> {
    let checked_value = epoll::delete(&self.0, source)?;
    Ok(checked_value)
  }

  pub fn pending(&self) -> io::Result<impl Iterator<Item = u64>> {
    let empty = Event {
      flags: EventFlags::empty(),
      data: EventData::new_u64(0),
    };
    let mut events = [empty; 2];
    #[cfg_attr(
      dylint_lib = "explicit051_no_machine_width",
      expect(
        explicit051_no_machine_width,
        reason = "The epoll event count bounds iteration over this native buffer."
      )
    )]
    let count = epoll::wait(&self.0, events.as_mut_slice(), Some(&Timespec::default()))?;
    Ok(events.into_iter().take(count).map(|event| event.data.u64()))
  }
}
