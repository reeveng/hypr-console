//! A cursor belongs to one item. The authenticated client rechecks read
//! authority on every poll. Keep the returned cursor after handling an event,
//! retry the same cursor to replay it, or drop it to unsubscribe. No subscriber
//! slots or queues survive on the service.
//!
//! The catalog indexes at most three notices per journal record. The append-only
//! volume bounds retention, so a valid cursor never loses a record. Recovery
//! rebuilds the same per-item order. Only the confirmed catalog is observable.
//! Each poll reads one entry without scanning unrelated changes.

use super::{Error, File, FileId, Grant, Never, User};
use alloc::{collections::BTreeMap, vec::Vec};
use console_core_number_conversion::{checked_index, fixed_index};
pub use console_core_state_machine::feed::Sequence;
use core::cmp::Ordering;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Subscription {
  pub user: User,
  pub grant: Grant,
  pub file: File,
  pub after: Sequence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
  #[doc = "Refresh this directory's immediate listing. No child names or identities are disclosed."]
  ChildrenChanged,
  #[doc = "The parent changed. The final component may also have changed."]
  Moved,
  Renamed,
  Removed,
  Revised([u8; 32]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Poll {
  Changed {
    event: Event,
    next: Subscription,
  },
  CaughtUp,
  #[doc = "Removal was consumed. This identity will never publish again."]
  Closed,
}

#[derive(Default)]
pub(super) struct Log(BTreeMap<FileId, Vec<Event>>);

impl Log {
  pub(super) fn record(&mut self, id: FileId, event: Event) -> Result<(), Never> {
    self.0.entry(id).or_default().push(event);
    Ok(())
  }

  fn events(&self, id: FileId) -> Result<&[Event], Never> {
    Ok(match self.0.get(&id) {
      Some(records) => records,
      None => &[],
    })
  }

  pub(super) fn head(&self, id: FileId) -> Result<Sequence, Never> {
    let Ok(events) = self.events(id);
    let Ok(length) = fixed_index(events.len());
    Ok(Sequence(length))
  }

  pub(super) fn poll(&self, subscription: Subscription) -> Result<Poll, Error> {
    let Ok(events) = self.events(FileId(subscription.file.identity));
    let position = checked_index(subscription.after.0).map_err(|_| Error::OutOfRange)?;

    match position.cmp(&events.len()) {
      Ordering::Greater => Err(Error::OutOfRange),
      Ordering::Equal => Ok(match events.last() {
        Some(Event::Removed) => Poll::Closed,
        Some(Event::ChildrenChanged | Event::Moved | Event::Renamed | Event::Revised(_))
        | None => Poll::CaughtUp,
      }),
      Ordering::Less => {
        let event = events.get(position).copied().ok_or(Error::Corrupt)?;
        let sequence = subscription.after.0.checked_add(1).ok_or(Error::Corrupt)?;
        let next = Subscription {
          after: Sequence(sequence),
          ..subscription
        };
        Ok(Poll::Changed { event, next })
      }
    }
  }
}
