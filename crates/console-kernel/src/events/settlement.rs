//! The trusted driver supplies the grant and authenticated source separately
//! from the provider's payload. Only the matching reservation can emit a
//! refund. The payload stays outside the machine, even for large replies.

use super::{Correlation, Grant, OperationSlot, Pending, Refund, Settlement, Source, Tick};
use console_core_computer_concepts::Equality;
use console_core_operation_slots::SlotEntry;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use core::cmp::Ordering;

type Slot = console_core_operation_slots::OperationSlot<Pending>;

struct Reservations<'grant> {
  grant: &'grant Grant,
  slot: Slot,
}

pub(super) enum Claim {
  Complete(Source, Correlation, Tick),
  Cancel(Source, Correlation, Tick),
  Expire(Tick),
  Revoke(Tick),
}

enum Release {
  Accepted(Refund),
  Expired(Refund),
}

impl EffectDependencies for Release {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Accepted(_) | Self::Expired(_) => &[Service::Resources],
    })
  }
}

#[doc = "Owner = The supervisor assigns one reservation slot per grant and charges its recorded owner."]
#[doc = "Lifetime = 1 outstanding generation until settlement, deadline or supervisor revocation."]
#[doc = "Cost = 1 fixed-size slot, at most 1 refund and no allocation or payload copy."]
#[doc = "Failure = An unauthorized or unrelated claim leaves the pending operation and its charge intact."]
#[doc = "Recovery = Resume the same grant or settle it before installing a fresh supervisor-issued ID."]
#[doc = "Late events = Check sender and full correlation before expiry. An accepted late reply only refunds."]
#[doc = "Authorize Initialize by supervisor -> Accepted, Expired"]
#[doc = "Authorize Complete by recorded provider -> Accepted, Expired"]
#[doc = "Authorize Cancel by grant owner -> Accepted, Expired"]
#[doc = "Authorize Expire by monotonic timer -> Expired"]
#[doc = "Authorize Revoke by consuming supervisor -> Accepted, Expired"]
impl<'grant> SingleEffectMachine for Reservations<'grant> {
  type Input = (&'grant Grant, Tick);
  type State = Self;
  type Request = Claim;
  type Effect = Release;

  fn initialize(
    &(grant, now): &Self::Input,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Release>, Never> {
    let effect = match previous {
      Some(existing) => match Equality::from(existing.grant.id == grant.id) {
        Equality::Equal => {
          return Ok(SingleTransition {
            state: existing,
            effect: None,
          });
        }
        Equality::Unequal => {
          let Ok(retired) = Self::handle(existing, Claim::Revoke(now));
          retired.effect
        }
      },
      None => None,
    };
    let Ok(slot) = Slot::vacant((), 0);
    Ok(SingleTransition {
      state: Self { grant, slot },
      effect,
    })
  }

  fn handle(mut state: Self, request: Claim) -> Result<SingleTransition<Self, Release>, Never> {
    let Ok(entry) = state.slot.entry();
    let effect = match entry {
      SlotEntry::Vacant(()) => None,
      SlotEntry::Occupied(active) => {
        let Ok(allowed) = request.authorize(state.grant, active);
        let generation = active.correlation.generation.0;
        let Ok(release) = state.release(generation, allowed);
        release
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Claim {
  fn authorize(self, grant: &Grant, active: &Pending) -> Result<Option<Tick>, Never> {
    let key = active.correlation;
    Ok(match self {
      Self::Complete(source, correlation, now) => {
        ((source, correlation) == (grant.replies_from, key)).then_some(now)
      }
      Self::Cancel(source, correlation, now) => {
        ((source, correlation) == (grant.owner, key)).then_some(now)
      }
      Self::Expire(now) => (now >= active.deadline).then_some(now),
      Self::Revoke(now) => Some(now),
    })
  }
}

impl Reservations<'_> {
  fn release(
    &mut self,
    generation: u64,
    authorized: Option<Tick>,
  ) -> Result<Option<Release>, Never> {
    let now = match authorized {
      Some(now) => now,
      None => return Ok(None),
    };
    let Ok(removed) = self.slot.remove(generation, ());
    let active = match removed {
      Some(active) => active,
      None => return Ok(None),
    };
    let Ok(release) = self.refund(active, now);
    Ok(Some(release))
  }

  fn refund(&self, active: Pending, now: Tick) -> Result<Release, Never> {
    let refund = Refund {
      owner: self.grant.owner,
      bytes: active.reserved,
    };
    Ok(match now.cmp(&active.deadline) {
      Ordering::Less => Release::Accepted(refund),
      Ordering::Equal | Ordering::Greater => Release::Expired(refund),
    })
  }
}

impl OperationSlot {
  pub(super) fn settle<T>(&mut self, claim: Claim, value: T) -> Result<Settlement<T>, Never> {
    let Ok(empty) = Slot::vacant((), 0);
    let current = Reservations {
      grant: &self.grant,
      slot: core::mem::replace(&mut self.pending, empty),
    };
    let Ok(next) = Reservations::handle(current, claim);
    self.pending = next.state.slot;
    Ok(match next.effect {
      None => Settlement::Ignored,
      Some(Release::Accepted(refund)) => Settlement::Complete { value, refund },
      Some(Release::Expired(refund)) => Settlement::Expired(refund),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ByteCount;
  use crate::events::{Begin, BeginError, DeviceId, OperationId, TargetId};
  use crate::identifiers::Uuid;
  use core::num::NonZeroU64;

  fn grant(bits: u128) -> Result<Grant, Never> {
    let Ok(id) = Uuid::from_bits(bits);
    Ok(Grant {
      id,
      owner: Source::Kernel,
      operation: OperationId(1),
      target: TargetId(2),
      replies_from: Source::Device(DeviceId(3)),
      lifetime: NonZeroU64::MIN,
      limit: ByteCount(10),
    })
  }

  #[test]
  fn restoring_a_different_grant_settles_the_previous_charge() -> Result<(), BeginError> {
    let Ok(first) = grant(1);
    let Ok(second) = grant(2);
    let Ok(mut active) = OperationSlot::new(first);
    let request = Begin {
      operation: active.grant.operation,
      target: active.grant.target,
      reserved: ByteCount(5),
    };
    let old = active.begin(Source::Kernel, request, Tick(0))?;
    let previous = Reservations {
      grant: &active.grant,
      slot: active.pending,
    };
    let Ok(restored) = Reservations::initialize(&(&active.grant, Tick(0)), Some(previous));
    assert!(restored.effect.is_none());
    let Ok(replaced) = Reservations::initialize(&(&second, Tick(1)), Some(restored.state));
    assert!(matches!(
      replaced.effect,
      Some(Release::Expired(Refund {
        owner: Source::Kernel,
        bytes: ByteCount(5)
      }))
    ));
    assert_eq!(replaced.state.grant.id, second.id);
    let stale = Claim::Complete(second.replies_from, old, Tick(1));
    let Ok(ignored) = Reservations::handle(replaced.state, stale);
    assert!(ignored.effect.is_none());
    Ok(())
  }
}
