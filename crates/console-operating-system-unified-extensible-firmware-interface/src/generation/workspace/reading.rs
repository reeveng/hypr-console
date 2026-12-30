//! Only a reviewed and still-live read can call the document provider.
use super::{DocumentAction, DocumentReading, Error, Field, StorageReplacement, line};
use console_operating_system_consoleos::interprocess_communication::{
  RequestIdentifier, storage::ReadQueue,
};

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
  pub(super) fn page(&self) -> Result<super::Page, super::Never> {
    Ok(match self.phase {
      Phase::Idle => super::Page::Reader,
      Phase::Review => super::Page::ReadReview,
      Phase::Queued => super::Page::ReadQueued,
    })
  }

  fn change(&mut self, phase: Phase) -> Result<(), super::Never> {
    use super::{FirmwareDisplay, Output, Paint};
    self.phase = phase;
    let Ok(page) = self.page();
    let Ok(_) = FirmwareDisplay.paint(Paint::Actions(page));
    Ok(())
  }

  pub(super) fn dismiss(&mut self) -> Result<(), Error> {
    self.phase = Phase::Idle;
    self.queue.restart().map_err(|_| Error::InvalidData)
  }

  pub(super) fn act(
    &mut self,
    action: DocumentAction,
    disk: &mut (impl DocumentReading + StorageReplacement),
  ) -> Result<Route, Error> {
    let Ok(()) = match action {
      DocumentAction::Save => line(format_args!("Reader write denied")),
      DocumentAction::Restart => return self.restart(disk),
      _ => return self.input(action, disk),
    };
    Ok(Route::Consumed)
  }

  fn restart(
    &mut self,
    disk: &mut (impl DocumentReading + StorageReplacement),
  ) -> Result<Route, Error> {
    self.dismiss()?;
    let Ok(()) = self.change(Phase::Idle);
    disk.replace_service()?;
    let _current = disk.reopen()?;
    let Ok(()) = line(format_args!("Reopened storage. Reader grants cleared"));
    Ok(Route::Consumed)
  }

  fn input(
    &mut self,
    action: DocumentAction,
    disk: &mut impl DocumentReading,
  ) -> Result<Route, Error> {
    match (self.phase, action) {
      (Phase::Idle, DocumentAction::Open) => {
        let Ok(()) = self.change(Phase::Review);
        let Ok(()) = line(format_args!("Allow Reader to read draft once? Y or N"));
        Ok(Route::Consumed)
      }
      (Phase::Review, _) => self.review(action),
      (Phase::Queued, _) => self.queued(action, disk),
      (Phase::Idle, DocumentAction::Deliver) => self.deliver(disk),
      (Phase::Idle, _) => Ok(Route::Forward),
    }
  }

  fn queued(
    &mut self,
    action: DocumentAction,
    disk: &mut impl DocumentReading,
  ) -> Result<Route, Error> {
    match action {
      DocumentAction::Revoke => self.revoke(),
      DocumentAction::Deliver => self.deliver(disk),
      _ => Ok(Route::Consumed),
    }
  }

  fn review(&mut self, action: DocumentAction) -> Result<Route, Error> {
    match action {
      DocumentAction::Approve => self.approve(),
      DocumentAction::Deny => {
        let Ok(()) = self.change(Phase::Idle);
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
    let Ok(()) = self.change(Phase::Queued);
    let Ok(()) = line(format_args!("Read queued. Enter delivers, X revokes"));
    Ok(Route::Consumed)
  }

  fn revoke(&mut self) -> Result<Route, Error> {
    self
      .queue
      .revoke(RequestIdentifier(self.latest))
      .map_err(|_| Error::InvalidData)?;
    let Ok(()) = self.change(Phase::Idle);
    let Ok(()) = line(format_args!("Reader grant revoked"));
    Ok(Route::Consumed)
  }

  fn deliver(&mut self, disk: &mut impl DocumentReading) -> Result<Route, Error> {
    let Ok(()) = self.change(Phase::Idle);
    let result = self.queue.deliver(
      RequestIdentifier(self.latest),
      disk,
      DocumentReading::reopen,
    );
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
