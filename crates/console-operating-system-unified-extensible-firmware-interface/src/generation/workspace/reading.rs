//! Only a reviewed and still-live read can call the document provider.
use super::{ClientIo, Documents, Error, Field, NO, OPEN, RESTART, SAVE, YES, line};
use console_operating_system_consoleos::interprocess_communication::{
  RequestIdentifier, storage::ReadQueue,
};

const DELIVER: u16 = 0x28;
const REVOKE: u16 = 0x1b;

#[derive(Default)]
pub(super) struct Reading {
  queue: ReadQueue,
  latest: u64,
  phase: Phase,
}

#[derive(Default, Clone, Copy)]
enum Phase {
  #[default]
  Idle,
  Review,
  Queued,
}

impl Reading {
  pub(super) fn dismiss(&mut self) -> Result<(), Error> {
    self.phase = Phase::Idle;
    self.queue.restart().map_err(|_| Error::InvalidData)
  }

  pub(super) fn key(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Route, Error> {
    let Ok(()) = match code {
      SAVE => line(format_args!("Reader write denied")),
      RESTART => return self.restart(disk),
      _ => return self.input(code, disk),
    };
    Ok(Route::Consumed)
  }

  fn restart(&mut self, disk: &mut impl ClientIo) -> Result<Route, Error> {
    self.dismiss()?;
    disk.replace_service()?;
    let _current = disk.reopen()?;
    let Ok(()) = line(format_args!("Reopened storage. Reader grants cleared"));
    Ok(Route::Consumed)
  }

  fn input(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Route, Error> {
    match (self.phase, code) {
      (Phase::Idle, OPEN) => {
        self.phase = Phase::Review;
        let Ok(()) = line(format_args!("Allow Reader to read draft once? Y or N"));
        Ok(Route::Consumed)
      }
      (Phase::Review, _) => self.review(code),
      (Phase::Queued, _) => self.queued(code, disk),
      (Phase::Idle, DELIVER) => self.deliver(disk),
      (Phase::Idle, _) => Ok(Route::Forward),
    }
  }

  fn queued(&mut self, code: u16, disk: &mut impl ClientIo) -> Result<Route, Error> {
    match code {
      REVOKE => self.revoke(),
      DELIVER => self.deliver(disk),
      _ => Ok(Route::Consumed),
    }
  }

  fn review(&mut self, code: u16) -> Result<Route, Error> {
    match code {
      YES => self.approve(),
      NO => {
        self.phase = Phase::Idle;
        let Ok(()) = line(format_args!("Reader access denied"));
        Ok(Route::Consumed)
      }
      _ => Ok(Route::Consumed),
    }
  }

  fn approve(&mut self) -> Result<Route, Error> {
    let next = self.latest.checked_add(1).ok_or(Error::Full)?;
    self
      .queue
      .allow_once(RequestIdentifier(next))
      .map_err(|_| Error::InvalidData)?;
    self.latest = next;
    self.phase = Phase::Queued;
    let Ok(()) = line(format_args!("Read queued. Enter delivers, X revokes"));
    Ok(Route::Consumed)
  }

  fn revoke(&mut self) -> Result<Route, Error> {
    self
      .queue
      .revoke(RequestIdentifier(self.latest))
      .map_err(|_| Error::InvalidData)?;
    self.phase = Phase::Idle;
    let Ok(()) = line(format_args!("Reader grant revoked"));
    Ok(Route::Consumed)
  }

  fn deliver(&mut self, disk: &mut impl ClientIo) -> Result<Route, Error> {
    self.phase = Phase::Idle;
    let result = self
      .queue
      .deliver(RequestIdentifier(self.latest), disk, Documents::reopen);
    let Ok(()) = match result {
      Err(_denied) => line(format_args!("Reader stale request denied")),
      Ok(Ok(Some(saved))) => {
        Field(saved.text).show("Document")?;
        line(format_args!("Reader opened revision {}", saved.number))
      }
      Ok(Ok(None)) => line(format_args!("No saved draft")),
      Ok(Err(fault)) => return Err(fault),
    };
    Ok(Route::Consumed)
  }
}

pub(super) enum Route {
  Consumed,
  Forward,
}
