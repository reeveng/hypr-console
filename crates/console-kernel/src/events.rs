//! Fixed-capacity event and effect primitives for a serialized kernel driver.
//! The driver supplies event and sender IDs from its routing context and
//! retains operation slots across reuse. The input queue replaces only the
//! newest snapshot so older snapshots and key edges keep their order.

#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_operation_slots::{InsertError, SlotEntry};
use console_kernel_handles::{ByteCount, ProcessId};

struct Queue<T, const N: usize> {
  slots: [Option<T>; N],
  head: u64,
  len: u64,
}

impl<T: Copy, const N: usize> Queue<T, N> {
  const EMPTY: Self = Self {
    slots: [None; N],
    head: 0,
    len: 0,
  };

  fn slot(&self, offset: u64) -> Result<u64, Never> {
    let Ok(capacity) = fixed_index(N);
    let before_wrap = capacity.within_limits_subtract(self.head);

    Ok(match offset.cmp(&before_wrap) {
      core::cmp::Ordering::Less => self.head.within_limits_add(offset),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        offset.within_limits_subtract(before_wrap)
      }
    })
  }

  fn free(&self) -> Result<u64, Never> {
    let Ok(capacity) = fixed_index(N);
    Ok(capacity.within_limits_subtract(self.len))
  }

  fn push_reserved(&mut self, item: T) -> Result<(), Never> {
    let Ok(tail) = self.slot(self.len);

    let Ok(position) = index(tail);

    match self.slots.get_mut(position) {
      Some(slot) => {
        *slot = Some(item);
        self.len = self.len.within_limits_add(1);
      }
      None => {}
    }

    Ok(())
  }

  fn push(&mut self, item: T) -> Result<(), T> {
    let Ok(free) = self.free();

    match free {
      0 => Err(item),
      _ => {
        let Ok(()) = self.push_reserved(item);

        Ok(())
      }
    }
  }

  fn tail_mut(&mut self) -> Result<Option<&mut T>, Never> {
    let last = match self.len.checked_sub(1) {
      Some(offset) => offset,
      None => return Ok(None),
    };
    let Ok(slot) = self.slot(last);

    let Ok(position) = index(slot);
    Ok(self.slots.get_mut(position).and_then(Option::as_mut))
  }

  fn pop(&mut self) -> Result<Option<T>, Never> {
    match self.len {
      0 => return Ok(None),
      _ => {}
    }

    let Ok(position) = index(self.head);
    let first = self.slots.get_mut(position).and_then(Option::take);
    let Ok(next_head) = self.slot(1);
    self.head = next_head;
    self.len = self.len.within_limits_subtract(1);

    Ok(first)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct EffectCredits(pub u32);

pub struct Proposal<'a, S, E> {
  pub next: S,
  pub effects: &'a [E],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Backpressure {
  Credits,
  Queue,
}

pub struct Transitions<S, E, const N: usize> {
  state: S,
  queue: Queue<E, N>,
}

impl<S: Copy, E: Copy, const N: usize> Transitions<S, E, N> {
  pub fn starting_with(state: S) -> Result<Self, Never> {
    Ok(Self {
      state,
      queue: Queue::EMPTY,
    })
  }

  pub fn state(&self) -> Result<&S, Never> {
    Ok(&self.state)
  }

  pub fn commit(
    &mut self,
    proposal: Proposal<'_, S, E>,
    credits: &mut EffectCredits,
  ) -> Result<(), Backpressure> {
    let cost = u32::try_from(proposal.effects.len()).map_err(|_wide| Backpressure::Credits)?;
    let remaining = credits.0.checked_sub(cost).ok_or(Backpressure::Credits)?;

    let Ok(free) = self.queue.free();

    match free.cmp(&u64::from(cost)) {
      core::cmp::Ordering::Less => return Err(Backpressure::Queue),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    for effect in proposal.effects {
      let Ok(()) = self.queue.push_reserved(*effect);
    }

    self.state = proposal.next;
    credits.0 = remaining;

    Ok(())
  }

  pub fn next_effect(&mut self) -> Result<Option<E>, Never> {
    self.queue.pop()
  }
}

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
  pub operation: OperationId,
  pub target: TargetId,
  pub generation: Generation,
}

pub struct Begin {
  pub operation: OperationId,
  pub target: TargetId,
  pub replies_from: Source,
  pub reserved: ByteCount,
}

struct Pending {
  correlation: Correlation,
  replies_from: Source,
  reserved: ByteCount,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BeginError {
  Busy,
  Exhausted,
}

pub struct Completion<T> {
  pub correlation: Correlation,
  pub value: T,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Settlement<T> {
  Ignored,
  Complete { value: T, refund: ByteCount },
}

pub struct OperationSlot {
  pending: console_core_operation_slots::OperationSlot<Pending>,
}

impl OperationSlot {
  pub const EMPTY: Self = {
    let Ok(pending) = console_core_operation_slots::OperationSlot::vacant((), 0);

    Self { pending }
  };

  pub fn begin(&mut self, request: Begin) -> Result<Correlation, BeginError> {
    let correlate = |generation| Correlation {
      operation: request.operation,
      target: request.target,
      generation: Generation(generation),
    };
    let generation = self
      .pending
      .insert_with(|generation| Pending {
        correlation: correlate(generation),
        replies_from: request.replies_from,
        reserved: request.reserved,
      })
      .map_err(|error| match error {
        InsertError::Occupied => BeginError::Busy,
        InsertError::Exhausted => BeginError::Exhausted,
      })?;

    Ok(correlate(generation))
  }

  pub fn complete<T>(&mut self, event: Envelope<Completion<T>>) -> Result<Settlement<T>, Never> {
    let Ok(entry) = self.pending.entry();

    match entry {
      SlotEntry::Occupied(pending) => {
        match Equality::from(pending.replies_from == event.source) {
          Equality::Equal => self.settle(event.payload),
          Equality::Unequal => Ok(Settlement::Ignored),
        }
      }
      SlotEntry::Vacant(()) => Ok(Settlement::Ignored),
    }
  }

  pub fn cancel(&mut self, correlation: Correlation) -> Result<Settlement<()>, Never> {
    self.settle(Completion {
      correlation,
      value: (),
    })
  }

  fn settle<T>(&mut self, completion: Completion<T>) -> Result<Settlement<T>, Never> {
    let correlation = completion.correlation;
    let Ok(occupant) = self.pending.get(correlation.generation.0);
    let pending = match occupant {
      Some(pending) => pending,
      None => return Ok(Settlement::Ignored),
    };

    match Equality::from(pending.correlation == correlation) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Settlement::Ignored),
    }

    let Ok(removed) = self.pending.remove(correlation.generation.0, ());

    refund_pending(completion, removed)
  }
}

fn refund_pending<T>(
  completion: Completion<T>,
  removed: Option<Pending>,
) -> Result<Settlement<T>, Never> {
  Ok(match removed {
    Some(settled) => Settlement::Complete {
      value: completion.value,
      refund: settled.reserved,
    },
    None => Settlement::Ignored,
  })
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
  use console_kernel_handles::{Boot, HandleError, Kernel};

  #[test]
  fn a_full_ring_rejects_replacement_and_wraps_in_arrival_order() {
    let mut queue = Queue::<u8, 3>::EMPTY;
    assert_eq!(queue.push(1), Ok(()));
    assert_eq!(queue.push(2), Ok(()));
    assert_eq!(queue.push(3), Ok(()));
    assert_eq!(queue.push(4), Err(4));
    assert_eq!(queue.pop(), Ok(Some(1)));
    assert_eq!(queue.push(4), Ok(()));
    let Ok(tail) = queue.tail_mut();
    assert_eq!(tail.as_deref(), Some(&4));

    for expected in [2, 3, 4] {
      assert_eq!(queue.pop(), Ok(Some(expected)));
    }

    assert_eq!(queue.pop(), Ok(None));
    assert_eq!(queue.tail_mut(), Ok(None));
    assert_eq!(queue.free(), Ok(3));
  }

  #[test]
  fn zero_capacity_never_admits_an_event() {
    let mut queue = Queue::<u8, 0>::EMPTY;
    assert_eq!(queue.push(1), Err(1));
    assert_eq!(queue.pop(), Ok(None));
    assert_eq!(queue.tail_mut(), Ok(None));
  }

  #[test]
  fn a_process_payload_cannot_override_its_kernel_sender() -> Result<(), HandleError> {
    let Boot {
      mut kernel,
      root,
      root_job,
      ..
    } = Kernel::boot(crate::HOSTED_MEMORY)?;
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
