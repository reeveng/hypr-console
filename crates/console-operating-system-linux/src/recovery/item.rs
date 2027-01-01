//! Automatic storage of one typed projection. A program supplies only its
//! recoverable value. None means a confirmed save, clear or discard. Each
//! live item owns a single lease, a bounded record and a monotonic timer.

use super::draft::{Drafts, Recovered, Reuse, Slot, check_length};
use super::{Outcome, Participant, Prepare};
use console_core_never::Never;
use console_core_state_machine::{ParseError, RecoveryRecord};
use console_core_time::{Duration, DurationArithmetic};
use console_program_contract::recovery::{
  Action, Change, Coverage, Event, Policy, ProgramCheckpoint, ResultOfWrite,
};
use console_operating_system_waiting::clock::{Instant, SystemMonotonicClock};
use std::io;
use std::path::Path;
use std::time::SystemTime;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
  Open,
  Later,
  Discard,
}

pub struct Recovery<T> {
  store: io::Result<Drafts>,
  slot: Option<Slot>,
  latest: Option<T>,
  machine: ProgramCheckpoint,
  start: Instant,
}

impl<T: RecoveryRecord + Clone> Recovery<T> {
  pub fn open() -> Result<Self, Never> {
    Self::new(Drafts::open(T::APPLICATION))
  }

  pub fn under(base: &Path) -> Result<Self, Never> {
    Self::new(Drafts::under(base, T::APPLICATION))
  }

  fn new(store: io::Result<Drafts>) -> Result<Self, Never> {
    let Ok(start) = SystemMonotonicClock::observe();
    let Ok(machine) = ProgramCheckpoint::new(Policy::Draft);
    Ok(Self {
      store,
      slot: None,
      latest: None,
      machine,
      start,
    })
  }

  fn drafts(&self) -> io::Result<&Drafts> {
    self
      .store
      .as_ref()
      .map_err(|fault| io::Error::from(fault.kind()))
  }

  pub fn id(&self) -> Result<Option<u128>, Never> {
    self.slot.as_ref().map(Slot::id).transpose()
  }

  #[doc = "Validate before asking. Later, an unknown version and a failed restore preserve the record."]
  pub fn restore(
    &mut self,
    mut select: impl FnMut(&T, SystemTime) -> io::Result<Review>,
  ) -> io::Result<Option<T>> {
    let mut failure = None;
    let found = self.candidates()?;

    for candidate in found {
      let opened = self.review_candidate(candidate, &mut select, &mut failure)?;

      match opened {
        Some(value) => return Ok(Some(value)),
        None => continue,
      }
    }

    failure.map_or(Ok(None), Err)
  }

  fn candidates(&self) -> io::Result<Vec<io::Result<Recovered>>> {
    match (&self.slot, &self.latest) {
      (None, None) => self.drafts().and_then(Drafts::discover),
      (Some(_), _) | (None, Some(_)) => Err(io::Error::from(io::ErrorKind::AlreadyExists)),
    }
  }

  fn decode(draft: Recovered) -> io::Result<(Slot, T, SystemTime)> {
    let value = T::from_bytes(&draft.bytes).map_err(|fault| match fault {
      ParseError::Version(_) => io::Error::new(io::ErrorKind::Unsupported, fault),
      ParseError::Truncated
      | ParseError::NotASnapshot
      | ParseError::Corrupt
      | ParseError::Trailing
      | ParseError::UnknownTag(_)
      | ParseError::NotText => io::Error::new(io::ErrorKind::InvalidData, fault),
    })?;
    Ok((draft.slot, value, draft.modified))
  }

  fn review_candidate(
    &mut self,
    candidate: io::Result<Recovered>,
    select: &mut impl FnMut(&T, SystemTime) -> io::Result<Review>,
    failure: &mut Option<io::Error>,
  ) -> io::Result<Option<T>> {
    match candidate.and_then(Self::decode) {
      Ok((slot, value, modified)) => self.review(slot, value, modified, select),
      Err(fault) => {
        *failure = Some(fault);
        Ok(None)
      }
    }
  }

  fn review(
    &mut self,
    mut slot: Slot,
    value: T,
    modified: SystemTime,
    select: &mut impl FnMut(&T, SystemTime) -> io::Result<Review>,
  ) -> io::Result<Option<T>> {
    let decision = select(&value, modified)?;

    match decision {
      Review::Open => {
        self.slot = Some(slot);
        self.latest = Some(value.clone());
        Ok(Some(value))
      }
      Review::Later => Ok(None),
      Review::Discard => slot.retire().map(|()| None),
    }
  }

  pub fn delay(&self) -> Result<Option<Duration>, Never> {
    let Ok(now) = SystemMonotonicClock::elapsed_since(self.start);
    let Ok(due) = self.machine.due();
    Ok(due.map(|at| at.within_limits_subtract(now)))
  }

  pub fn update(&mut self, value: Option<T>) -> io::Result<()> {
    let Ok(now) = SystemMonotonicClock::elapsed_since(self.start);
    self.update_at(value, now)
  }

  #[doc = "Clear the payload before retiring its slot so a failed deletion retries only deletion."]
  fn update_at(&mut self, value: Option<T>, now: Duration) -> io::Result<()> {
    let (change, prepare) = match (value == self.latest, &value, &self.slot) {
      (true, _, _) => return Ok(()),
      (false, None, None) => (Change::Covered, None),
      (false, None, Some(_)) => (Change::Edited, Some(Event::Prepare)),
      (false, Some(_), _) => (Change::Edited, None),
    };
    self.latest = value;
    let Ok(_deferred) = self.machine.send(now, Event::Changed(change));
    self.prepare_if_needed(now, prepare)
  }

  fn prepare_if_needed(&mut self, now: Duration, prepare: Option<Event>) -> io::Result<()> {
    match prepare {
      Some(event) => self.drive(now, event).map(|_| ()),
      None => Ok(()),
    }
  }

  pub fn discard(&mut self) -> io::Result<()> {
    self.update(None)?;

    match self.slot.as_ref().map(|_| Event::Prepare) {
      Some(event) => {
        let Ok(now) = SystemMonotonicClock::elapsed_since(self.start);
        self.drive(now, event).map(|_| ())
      }
      None => Ok(()),
    }
  }

  pub fn flush(&mut self) -> io::Result<Outcome> {
    let Ok(now) = SystemMonotonicClock::elapsed_since(self.start);
    self.drive(now, Event::Prepare)
  }

  pub fn turn(&mut self, endpoint: Option<&Participant>) -> io::Result<()> {
    self.turn_with(endpoint, || Ok(()))
  }

  pub fn turn_with(
    &mut self,
    endpoint: Option<&Participant>,
    confirm_position: impl FnOnce() -> io::Result<()>,
  ) -> io::Result<()> {
    let polled = endpoint.map(Participant::poll).transpose()?;
    let request = polled.flatten();
    let Ok(now) = SystemMonotonicClock::elapsed_since(self.start);

    match request {
      Some(pending) => self.respond(now, pending, confirm_position),
      None => self.drive(now, Event::Poll).map(|_| ()),
    }
  }

  fn respond(
    &mut self,
    now: Duration,
    pending: Prepare,
    confirm_position: impl FnOnce() -> io::Result<()>,
  ) -> io::Result<()> {
    let result = self.drive(now, Event::Prepare);
    let confirmed = result.and_then(|outcome| confirm_position().map(|()| outcome));
    let reply = match &confirmed {
      Ok(outcome) => *outcome,
      Err(_reported_to_owner) => Outcome::AtRisk,
    };
    pending.reply(reply)?;
    confirmed.map(|_| ())
  }

  #[doc = "The synchronous provider reconciles interrupted durability confirmation before publishing."]
  fn drive(&mut self, now: Duration, event: Event) -> io::Result<Outcome> {
    let Ok(action) = self.machine.send(now, event);
    let write = match action {
      None => {
        let Ok(current) = self.coverage();
        return Ok(current);
      }
      Some(Action::Lookup(_)) => return Err(io::Error::from(io::ErrorKind::InvalidData)),
      Some(Action::Publish(write)) => write,
    };
    let result = self.publish();
    let outcome = match &result {
      Ok(()) => ResultOfWrite::Committed,
      Err(fault) => {
        let refused = [
          io::ErrorKind::PermissionDenied,
          io::ErrorKind::InvalidData,
          io::ErrorKind::FileTooLarge,
        ];
        refused
          .into_iter()
          .find(|kind| *kind == fault.kind())
          .map_or(ResultOfWrite::Transient, |_| ResultOfWrite::Refused)
      }
    };
    let Ok(_no_concurrent_edit) = self.machine.send(now, Event::Finished(write, outcome));
    result.map(|()| Outcome::Committed(write.revision))
  }

  fn coverage(&self) -> Result<Outcome, Never> {
    let Ok(coverage) = self.machine.coverage();
    Ok(match coverage {
      Coverage::Current(_) => Outcome::Current,
      Coverage::Ephemeral => Outcome::Ephemeral,
      Coverage::Pending | Coverage::AtRisk => Outcome::AtRisk,
    })
  }

  fn publish(&mut self) -> io::Result<()> {
    let value = match self.latest.as_ref() {
      Some(value) => value,
      None => return self.retire(),
    };
    let Ok(bytes) = value.to_bytes();
    check_length(&bytes)?;
    self.publish_bytes(&bytes)
  }

  fn retire(&mut self) -> io::Result<()> {
    let pending = self.slot.as_mut().ok_or(io::ErrorKind::InvalidData)?;
    pending.retire()?;
    self.slot = None;
    Ok(())
  }

  fn publish_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
    let reuse = self.slot.as_mut().map(Slot::reuse).transpose()?;

    match reuse {
      Some(Reuse::Released) => self.slot = None,
      Some(Reuse::Active) | None => {}
    }

    self.write_slot(bytes)
  }

  fn write_slot(&mut self, bytes: &[u8]) -> io::Result<()> {
    match &mut self.slot {
      Some(active) => active.publish(bytes),
      None => {
        let store = self.drafts()?;
        let reserved = store.reserve()?;
        self.slot.insert(reserved).publish(bytes)
      }
    }
  }
}
