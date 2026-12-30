//! Admission and budget transitions calculated before changing a queue. A
//! send moves already-paid handles into the message and charges its header
//! and bytes to the sender. Receipt releases the message charge and moves
//! only the handle charge to the receiver.

use console_core_arithmetic::checked_in;
use core::cmp::Ordering;

use super::{
  Budget, ByteCount, HandleError, MESSAGE_BYTES_LIMIT, MESSAGE_COST, MESSAGE_HANDLES_LIMIT,
  WAITING_MESSAGES_LIMIT,
};

#[cfg(kani)]
#[path = "../proofs/accounting.rs"]
mod proofs;

pub(super) enum DeliveryJobs {
  SameJob,
  DifferentJobs(Budget),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeliveryCharges {
  SameJob(u64),
  DifferentJobs { sending: u64, receiving: u64 },
}

pub(super) fn charge_within(budget: Budget, amount: u64) -> Result<u64, HandleError> {
  let charged = budget
    .charged
    .0
    .checked_add(amount)
    .ok_or(HandleError::OverBudget)?;

  checked_in(charged, ..=budget.share.0).map_err(|_outside_share| HandleError::OverBudget)
}

pub(super) fn refund_charge(charged: ByteCount, amount: u64) -> Result<u64, HandleError> {
  charged.0.checked_sub(amount).ok_or(HandleError::BadState)
}

pub(super) struct DeliveryCost {
  pub(super) message: u64,
  pub(super) handles: u64,
}

pub(super) fn delivery_charges(
  sending: Budget,
  jobs: DeliveryJobs,
  DeliveryCost { message, handles }: DeliveryCost,
) -> Result<DeliveryCharges, HandleError> {
  let queued = message.checked_add(handles).ok_or(HandleError::BadState)?;
  let left = refund_charge(sending.charged, queued)?;

  match jobs {
    DeliveryJobs::SameJob => {
      let after_release = Budget {
        share: sending.share,
        charged: ByteCount(left),
      };

      charge_within(after_release, handles).map(DeliveryCharges::SameJob)
    }
    DeliveryJobs::DifferentJobs(receiving) => {
      let received = charge_within(receiving, handles)?;

      Ok(DeliveryCharges::DifferentJobs {
        sending: left,
        receiving: received,
      })
    }
  }
}

pub(super) struct MessageSize {
  pub(super) bytes: u64,
  pub(super) handles: u64,
}

pub(super) fn message_cost(size: MessageSize) -> Result<u64, HandleError> {
  let bytes = size.bytes.cmp(&u64::from(MESSAGE_BYTES_LIMIT));
  let handles = size.handles.cmp(&u64::from(MESSAGE_HANDLES_LIMIT));

  match (bytes, handles) {
    (Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => MESSAGE_COST
      .0
      .checked_add(size.bytes)
      .ok_or(HandleError::OverBudget),
    (Ordering::Greater, _) | (_, Ordering::Greater) => Err(HandleError::MessageTooLarge),
  }
}

pub(super) fn waiting_room(waiting: u64) -> Result<(), HandleError> {
  match ::core::cmp::PartialOrd::partial_cmp(&(waiting), &(u64::from(WAITING_MESSAGES_LIMIT))) {
    Some(::core::cmp::Ordering::Less) => Ok(()),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
      Err(HandleError::ChannelFull)
    }
  }
}
