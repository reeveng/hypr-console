//! Fixed-capacity event and effect primitives for a serialized kernel driver.
//! The driver supplies event and sender IDs from its routing context and
//! retains operation slots across reuse. The input queue replaces only the
//! newest snapshot so older snapshots and key edges keep their order.

#![forbid(unsafe_code)]

mod settlement;

use console_core_never::Never;
use console_core_operation_slots::{InsertError, SlotEntry};
use console_core_state_machine::bounded::Queue;
pub use console_core_state_machine::bounded::{
  Backpressure, EffectCredits, Proposal, Transitions,
};
use console_kernel_handles::{ByteCount, ProcessId};
use settlement::Claim;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoutedEvent {}

pub type EventId = crate::identifiers::Uuid<RoutedEvent>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
  Kernel,
  Process(ProcessId),
  Device(DeviceId),
}

pub struct Envelope<T> {
  id: EventId,
  source: Source,
  payload: T,
}

impl<T> Envelope<T> {
  pub fn from_process(id: EventId, sender: ProcessId, payload: T) -> Result<Self, Never> {
    Self::from_context(id, Source::Process(sender), payload)
  }

  pub fn from_context(id: EventId, sender: Source, payload: T) -> Result<Self, Never> {
    Ok(Self {
      id,
      source: sender,
      payload,
    })
  }

  pub fn id(&self) -> Result<EventId, Never> {
    Ok(self.id)
  }

  pub fn source(&self) -> Result<Source, Never> {
    Ok(self.source)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correlation {
  grant: crate::identifiers::Uuid<GrantId>,
  pub operation: OperationId,
  pub target: TargetId,
  pub generation: Generation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tick(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantId {}

#[doc = "A supervisor assigns a unique grant ID and a dedicated share of the"]
#[doc = "owner's budget. Only the trusted driver installs grants and stamps sources."]
#[doc = "Each slot permits one outstanding effect with a fixed maximum lifetime."]
pub struct Grant {
  pub id: crate::identifiers::Uuid<GrantId>,
  pub owner: Source,
  pub operation: OperationId,
  pub target: TargetId,
  pub replies_from: Source,
  pub limit: ByteCount,
  pub lifetime: core::num::NonZeroU64,
}

#[derive(Clone, Copy)]
pub struct Begin {
  pub operation: OperationId,
  pub target: TargetId,
  pub reserved: ByteCount,
}

struct Pending {
  correlation: Correlation,
  deadline: Tick,
  reserved: ByteCount,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BeginError {
  Denied,
  OverBudget,
  DeadlineOverflow,
  Busy,
  Exhausted,
}

impl From<InsertError> for BeginError {
  fn from(error: InsertError) -> Self {
    match error {
      InsertError::Occupied => Self::Busy,
      InsertError::Exhausted => Self::Exhausted,
    }
  }
}

pub struct Completion<T> {
  pub correlation: Correlation,
  pub value: T,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Refund {
  pub owner: Source,
  pub bytes: ByteCount,
}

#[derive(Debug, PartialEq, Eq)]
#[must_use = "return the reservation to its recorded owner exactly once"]
pub enum Settlement<T> {
  Ignored,
  Complete { value: T, refund: Refund },
  Expired(Refund),
}

pub struct OperationSlot {
  grant: Grant,
  pending: console_core_operation_slots::OperationSlot<Pending>,
}

impl OperationSlot {
  pub const fn new(grant: Grant) -> Result<Self, Never> {
    let Ok(pending) = console_core_operation_slots::OperationSlot::vacant((), 0);
    Ok(Self { grant, pending })
  }

  #[doc = "Supply the authenticated caller and the driver's monotonic clock."]
  #[doc = "A refusal consumes neither a generation nor the outstanding reservation."]
  pub fn begin(
    &mut self,
    caller: Source,
    request: Begin,
    now: Tick,
  ) -> Result<Correlation, BeginError> {
    let grant = &self.grant;
    ((caller, request.operation, request.target) == (grant.owner, grant.operation, grant.target))
      .then_some(())
      .ok_or(BeginError::Denied)?;
    (request.reserved.0 <= grant.limit.0)
      .then_some(())
      .ok_or(BeginError::OverBudget)?;
    let end = now
      .0
      .checked_add(grant.lifetime.get())
      .ok_or(BeginError::DeadlineOverflow)?;
    self.pending.insert_checked(|generation| {
      let correlation = Correlation {
        grant: grant.id,
        operation: grant.operation,
        target: grant.target,
        generation: Generation(generation),
      };
      let pending = Pending {
        correlation,
        deadline: Tick(end),
        reserved: request.reserved,
      };
      Ok((pending, correlation))
    })
  }

  pub fn complete<T>(
    &mut self,
    event: Envelope<Completion<T>>,
    now: Tick,
  ) -> Result<Settlement<T>, Never> {
    let Completion { correlation, value } = event.payload;
    self.settle(Claim::Complete(event.source, correlation, now), value)
  }

  pub fn cancel(
    &mut self,
    caller: Source,
    correlation: Correlation,
    now: Tick,
  ) -> Result<Settlement<()>, Never> {
    self.settle(Claim::Cancel(caller, correlation, now), ())
  }

  #[doc = "Schedule this deadline even when the provider never responds."]
  pub fn deadline(&self) -> Result<Option<Tick>, Never> {
    let Ok(entry) = self.pending.entry();
    Ok(match entry {
      SlotEntry::Occupied(pending) => Some(pending.deadline),
      SlotEntry::Vacant(()) => None,
    })
  }

  pub fn expire(&mut self, now: Tick) -> Result<Settlement<()>, Never> {
    self.settle(Claim::Expire(now), ())
  }

  #[doc = "Retire the entire grant on supervisor teardown. A replacement gets a fresh ID."]
  pub fn revoke(mut self, now: Tick) -> Result<Settlement<()>, Never> {
    self.settle(Claim::Revoke(now), ())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEdge {
  Press,
  Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
  Key {
    code: u16,
    edge: KeyEdge,
  },
  Position {
    device: DeviceId,
    sequence: Sequence,
    x: i32,
    y: i32,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
  #[doc = "Private to this input queue. A routed envelope receives its own UUID."]
  pub id: Sequence,
  pub input: Input,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Admission {
  Enqueued,
  Replaced(Sequence),
}

#[derive(Debug, PartialEq, Eq)]
pub enum InputFault {
  Backpressure(InputEvent),
  Stale(InputEvent),
}

pub struct InputQueue<const N: usize>(Queue<InputEvent, N>);

impl<const N: usize> InputQueue<N> {
  pub const EMPTY: Self = Self(Queue::EMPTY);

  pub fn offer(&mut self, event: InputEvent) -> Result<Admission, InputFault> {
    let Ok(tail) = self.0.tail_mut();

    match tail {
      Some(previous) => {
        let Ok(action) = replacement(previous.input, event.input);

        match action {
          Replacement::Append => {}
          Replacement::Newer => {
            let superseded = previous.id;
            *previous = event;

            return Ok(Admission::Replaced(superseded));
          }
          Replacement::Stale => return Err(InputFault::Stale(event)),
        }
      }
      None => {}
    }

    self.enqueue(event)
  }

  fn enqueue(&mut self, event: InputEvent) -> Result<Admission, InputFault> {
    self.0.push(event).map_err(InputFault::Backpressure)?;

    Ok(Admission::Enqueued)
  }

  pub fn take(&mut self) -> Result<Option<InputEvent>, Never> {
    self.0.pop()
  }
}

enum Replacement {
  Append,
  Newer,
  Stale,
}

fn replacement(previous: Input, next: Input) -> Result<Replacement, Never> {
  Ok(match (previous, next) {
    (
      Input::Position {
        device, sequence, ..
      },
      Input::Position {
        device: incoming,
        sequence: incoming_sequence,
        ..
      },
    ) => match (device == incoming, incoming_sequence.0 > sequence.0) {
      (true, true) => Replacement::Newer,
      (true, false) => Replacement::Stale,
      (false, _) => Replacement::Append,
    },
    (Input::Position { .. }, Input::Key { .. })
    | (Input::Key { .. }, Input::Position { .. } | Input::Key { .. }) => Replacement::Append,
  })
}

#[cfg(kani)]
#[path = "../proofs/events.rs"]
mod proofs;

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scheduling::{InvalidRunSlot, RoundRobin, RunSlot, RunnableSlots};
  use console_kernel_handles::{Boot, HandleError, Kernel};

  #[test]
  fn backpressure_cannot_skip_a_runnable_slot() -> Result<(), InvalidRunSlot> {
    let first = RunSlot::within(0)?;
    let second = RunSlot::within(1)?;
    let Ok(one) = RunnableSlots::EMPTY.wake(first);
    let Ok(both) = one.wake(second);
    let Ok(start) = RoundRobin::starting_at(first);
    let Ok(mut turns) = Transitions::<_, RunSlot, 1>::starting_with(start);
    let mut credits = EffectCredits(0);
    assert_eq!(
      turns.dispatch(both, &mut credits),
      Err(Backpressure::Credits)
    );
    assert_eq!(turns.state(), Ok(&start));
    assert_eq!(turns.next_effect(), Ok(None));

    credits = EffectCredits(1);
    assert_eq!(turns.dispatch(both, &mut credits), Ok(()));
    assert_eq!(credits, EffectCredits(0));
    assert_eq!(turns.dispatch(RunnableSlots::EMPTY, &mut credits), Ok(()));
    credits = EffectCredits(1);
    assert_eq!(turns.dispatch(both, &mut credits), Err(Backpressure::Queue));
    assert_eq!(credits, EffectCredits(1));
    assert_eq!(turns.next_effect(), Ok(Some(first)));
    assert_eq!(turns.dispatch(both, &mut credits), Ok(()));
    assert_eq!(turns.next_effect(), Ok(Some(second)));
    assert_eq!(turns.next_effect(), Ok(None));
    Ok(())
  }

  #[test]
  fn a_process_payload_cannot_override_its_kernel_sender() -> Result<(), HandleError> {
    let Boot {
      mut kernel,
      root,
      root_job,
      ..
    } = Kernel::boot(ByteCount(268_435_456))?;
    let browser = kernel.create_process(root, root_job)?;
    let mut ids = crate::identifiers::Registry::<1>::EMPTY;
    let id = ids
      .issue(|bytes| {
        *bytes = [0x5a; 16];
        Ok::<_, Never>(())
      })
      .map_err(|_| HandleError::NoResources)?;
    let Ok(event) = Envelope::from_process(id, browser.id, root);
    let Ok(sender) = event.source();
    let Ok(stamped_id) = event.id();

    assert_eq!(sender, Source::Process(browser.id));
    assert_eq!(stamped_id, id);
    assert_eq!(event.payload, root);

    Ok(())
  }
}
