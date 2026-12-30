//! Keep the oldest message in the endpoint. Additional messages retain their
//! ordered index, including for revocation of capabilities in transit.

use alloc::collections::BTreeMap;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;

use super::{MessageId, QueuedMessage};

#[doc = "Only the occupied state owns an index, so direct packets cannot bypass an orphaned tail."]
pub(super) enum WaitingMessages {
  Empty,
  Occupied {
    first: (MessageId, QueuedMessage),
    additional: BTreeMap<MessageId, QueuedMessage>,
  },
}

impl WaitingMessages {
  pub(super) fn count(&self) -> Result<u64, Never> {
    Ok(match self {
      Self::Empty => 0,
      Self::Occupied { additional, .. } => {
        let Ok(count) = fixed_index(additional.len());
        count.within_limits_add(1)
      }
    })
  }

  pub(super) fn front(&self) -> Result<Option<&QueuedMessage>, Never> {
    Ok(match self {
      Self::Empty => None,
      Self::Occupied {
        first: (_, message),
        ..
      } => Some(message),
    })
  }

  pub(super) fn push(
    &mut self,
    identifier: MessageId,
    message: QueuedMessage,
  ) -> Result<(), Never> {
    match self {
      Self::Empty => {
        *self = Self::Occupied {
          first: (identifier, message),
          additional: BTreeMap::new(),
        };
      }
      Self::Occupied { additional, .. } => {
        let _previous = additional.insert(identifier, message);
      }
    }

    Ok(())
  }

  pub(super) fn pop(&mut self) -> Result<Option<QueuedMessage>, Never> {
    let (first, mut additional) = match core::mem::replace(self, Self::Empty) {
      Self::Empty => return Ok(None),
      Self::Occupied { first, additional } => (first, additional),
    };
    *self = match additional.pop_first() {
      Some(next) => Self::Occupied {
        first: next,
        additional,
      },
      None => Self::Empty,
    };
    Ok(Some(first.1))
  }

  pub(super) fn get_mut(
    &mut self,
    identifier: MessageId,
  ) -> Result<Option<&mut QueuedMessage>, Never> {
    Ok(match self {
      Self::Empty => None,
      Self::Occupied {
        first: (key, message),
        additional,
      } => match Equality::from(*key == identifier) {
        Equality::Equal => Some(message),
        Equality::Unequal => additional.get_mut(&identifier),
      },
    })
  }

  pub(super) fn into_messages(self) -> Result<impl Iterator<Item = QueuedMessage>, Never> {
    let (first, rest) = match self {
      Self::Empty => (None, None),
      Self::Occupied { first, additional } => (Some(first.1), Some(additional.into_values())),
    };
    Ok(first.into_iter().chain(rest.into_iter().flatten()))
  }

  #[cfg(test)]
  pub(super) fn entries(
    &self,
  ) -> Result<impl Iterator<Item = (&MessageId, &QueuedMessage)>, Never> {
    let (first, rest) = match self {
      Self::Empty => (None, None),
      Self::Occupied {
        first: (key, message),
        additional,
      } => (Some((key, message)), Some(additional.iter())),
    };
    Ok(first.into_iter().chain(rest.into_iter().flatten()))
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

    let mut waiting = WaitingMessages::Empty;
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
