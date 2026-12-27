//! Keep the oldest message in the endpoint. Additional messages retain their
//! ordered index, including for revocation of capabilities in transit.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
use alloc::collections::BTreeMap;

use console_core_never::Never;
use console_core_number_conversion::fixed_index;

use super::{MessageId, QueuedMessage};

pub(super) enum QueueStatus {
  Empty,
  Occupied,
}

pub(super) struct WaitingMessages {
  first: Option<(MessageId, QueuedMessage)>,
  additional: BTreeMap<MessageId, QueuedMessage>,
}

impl WaitingMessages {
  pub(super) const EMPTY: Self = Self {
    first: None,
    additional: BTreeMap::new(),
  };

  pub(super) fn count(&self) -> Result<u64, Never> {
    let Ok(additional) = fixed_index(self.additional.len());

    Ok(
      self
        .first
        .as_ref()
        .map_or(additional, |_| additional.within_limits_add(1)),
    )
  }

  pub(super) fn status(&self) -> Result<QueueStatus, Never> {
    Ok(
      self
        .first
        .as_ref()
        .map_or(QueueStatus::Empty, |_| QueueStatus::Occupied),
    )
  }

  pub(super) fn front(&self) -> Result<Option<&QueuedMessage>, Never> {
    Ok(self.first.as_ref().map(|(_, message)| message))
  }

  pub(super) fn push(
    &mut self,
    identifier: MessageId,
    message: QueuedMessage,
  ) -> Result<(), Never> {
    let Ok(status) = self.status();

    match status {
      QueueStatus::Empty => self.first = Some((identifier, message)),
      QueueStatus::Occupied => {
        let _previous = self.additional.insert(identifier, message);
      }
    }

    Ok(())
  }

  pub(super) fn pop(&mut self) -> Result<Option<QueuedMessage>, Never> {
    let earliest = self.first.take();
    self.first = self.additional.pop_first();

    Ok(earliest.map(|(_, message)| message))
  }

  pub(super) fn get_mut(
    &mut self,
    identifier: MessageId,
  ) -> Result<Option<&mut QueuedMessage>, Never> {
    Ok(
      match self.first.as_mut().reject(|(key, _)| *key != identifier) {
        Some((_, message)) => Some(message),
        None => self.additional.get_mut(&identifier),
      },
    )
  }

  pub(super) fn into_messages(self) -> Result<impl Iterator<Item = QueuedMessage>, Never> {
    Ok(
      self
        .first
        .into_iter()
        .map(|(_, message)| message)
        .chain(self.additional.into_values()),
    )
  }

  #[cfg(test)]
  pub(super) fn entries(
    &self,
  ) -> Result<impl Iterator<Item = (&MessageId, &QueuedMessage)>, Never> {
    Ok(
      self
        .first
        .iter()
        .map(|(key, message)| (key, message))
        .chain(self.additional.iter()),
    )
  }
}

#[cfg(kani)]
mod proofs {
  use super::*;
  use crate::{Carried, ObjectId, QueuedBytes};

  fn packet(byte: u8) -> QueuedMessage {
    QueuedMessage {
      bytes: QueuedBytes::Packet([byte; 24]),
      handles: Carried::new(),
      paid_by: ObjectId(1),
      cost: 88,
    }
  }

  #[kani::proof]
  fn an_inline_message_can_only_be_found_under_its_own_identifier() {
    let identifier = MessageId(kani::any());
    let other = MessageId(kani::any());
    kani::assume(identifier != other);
    let initial: u8 = kani::any();
    let changed: u8 = kani::any();

    let mut waiting = WaitingMessages::EMPTY;
    let Ok(()) = waiting.push(identifier, packet(initial));
    let Ok(count) = waiting.count();
    assert!(count == 1);

    let Ok(wrong) = waiting.get_mut(other);
    assert!(wrong.is_none());
    let Ok(right) = waiting.get_mut(identifier);
    right.unwrap().bytes = QueuedBytes::Packet([changed; 24]);

    let Ok(popped) = waiting.pop();
    assert!(
      matches!(popped.map(|message| message.bytes), Some(QueuedBytes::Packet(bytes)) if bytes == [changed; 24])
    );
    let Ok(missing) = waiting.get_mut(identifier);
    assert!(missing.is_none());
    let Ok(count) = waiting.count();
    assert!(count == 0);
  }
}
