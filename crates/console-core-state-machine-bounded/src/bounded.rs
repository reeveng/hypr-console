//! Commit a machine transition and its effects together without allocating.
//! One credit admits one effect. Zero-effect requests can still advance state
//! with a full queue or an empty budget. Rejection preserves the old state,
//! earlier work and credits. The driver owns retrying the original request.
//!
//! Use [`Transitions::dispatch`] for single-effect machines and
//! [`Transitions::dispatch_multi`] for machines that emit a sequence.
//! Drain accepted work with [`Transitions::next_effect`] before executing it.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract, checked_in};
use console_core_number_conversion::{fixed_index, index};
use console_core_state_machine_contract::{
  EffectCollector, MultiEffectMachine, Never, Queued, SingleEffectMachine,
};

#[doc = "A fixed-capacity FIFO. A full queue returns the rejected value to its caller."]
#[derive(Clone, Copy)]
pub struct Queue<T, const N: usize> {
  slots: [Option<T>; N],
  head: u64,
  len: u64,
}

impl<T, const N: usize> Queue<T, N> {
  pub const EMPTY: Self = Self {
    slots: [const { None }; N],
    head: 0,
    len: 0,
  };

  fn slot(&self, offset: u64) -> Result<u64, Never> {
    let Ok(capacity) = fixed_index(N);
    let before_wrap = capacity.within_limits_subtract(self.head);

    Ok(match offset.checked_sub(before_wrap) {
      Some(wrapped) => wrapped,
      None => self.head.within_limits_add(offset),
    })
  }

  fn free(&self) -> Result<u64, Never> {
    let Ok(capacity) = fixed_index(N);
    Ok(capacity.within_limits_subtract(self.len))
  }

  pub fn push(&mut self, item: T) -> Result<(), T> {
    let Ok(free) = self.free();

    match free {
      0 => return Err(item),
      1.. => {}
    }

    let Ok(tail) = self.slot(self.len);
    let Ok(position) = index(tail);

    let destination = self.slots.get_mut(position);

    match destination {
      Some(slot @ None) => {
        *slot = Some(item);
        self.len = self.len.within_limits_add(1);
        Ok(())
      }
      Some(Some(_)) | None => Err(item),
    }
  }

  fn truncate(&mut self, start: u64) -> Result<(), Never> {
    for offset in start..self.len {
      let Ok(slot) = self.slot(offset);
      let Ok(position) = index(slot);

      let destination = self.slots.get_mut(position);

      match destination {
        Some(entry) => *entry = None,
        None => {}
      }
    }

    self.len = start;
    Ok(())
  }

  pub fn tail_mut(&mut self) -> Result<Option<&mut T>, Never> {
    let last = match self.len.checked_sub(1) {
      Some(offset) => offset,
      None => return Ok(None),
    };
    let Ok(slot) = self.slot(last);

    let Ok(position) = index(slot);
    let tail = self.slots.get_mut(position).and_then(Option::as_mut);
    Ok(tail)
  }

  pub fn pop(&mut self) -> Result<Option<T>, Never> {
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

#[doc = "Count every offer, even after the ring fills. Insufficient credits take"]
#[doc = "precedence over a full queue, just as they do for a precomputed proposal."]
enum EffectAdmission {
  Staging(u32),
  QueueFull(u32),
  OutOfCredits,
}

#[doc = "Stage work in the ring's unused tail. The exclusive borrow keeps the"]
#[doc = "driver from draining a partial turn. No second ring is needed."]
struct Turn<'a, E, const N: usize> {
  queue: &'a mut Queue<E, N>,
  start: u64,
  admission: EffectAdmission,
}

impl<'a, E, const N: usize> Turn<'a, E, N> {
  fn begin(queue: &'a mut Queue<E, N>, credits: &EffectCredits) -> Result<Self, Never> {
    Ok(Self {
      start: queue.len,
      queue,
      admission: EffectAdmission::Staging(credits.0),
    })
  }

  fn finish(self, credits: &mut EffectCredits) -> Result<(), Backpressure> {
    let failure = match self.admission {
      EffectAdmission::Staging(left) => {
        credits.0 = left;
        return Ok(());
      }
      EffectAdmission::OutOfCredits => Backpressure::Credits,
      EffectAdmission::QueueFull(_) => Backpressure::Queue,
    };

    let Ok(()) = self.queue.truncate(self.start);
    Err(failure)
  }
}

impl<E, const N: usize> EffectCollector<E> for Turn<'_, E, N> {
  fn offer(&mut self, effect: E) -> Result<(), Never> {
    self.admission = match self.admission {
      EffectAdmission::OutOfCredits
      | EffectAdmission::Staging(0)
      | EffectAdmission::QueueFull(0) => EffectAdmission::OutOfCredits,
      EffectAdmission::QueueFull(left) => {
        EffectAdmission::QueueFull(left.within_limits_subtract(1))
      }
      EffectAdmission::Staging(left) => {
        let remaining = left.within_limits_subtract(1);

        let staged = self.queue.push(effect);

        match staged {
          Ok(()) => EffectAdmission::Staging(remaining),
          Err(_full) => EffectAdmission::QueueFull(remaining),
        }
      }
    };
    Ok(())
  }
}

#[doc = "A copyable machine state and its fixed-capacity queue of pending effects."]
pub struct Transitions<S, E, const N: usize> {
  state: S,
  queue: Queue<E, N>,
}

impl<S: Copy, E, const N: usize> Transitions<S, E, N> {
  pub fn starting_with(state: S) -> Result<Self, Never> {
    Ok(Self {
      state,
      queue: Queue::EMPTY,
    })
  }

  pub fn state(&self) -> Result<&S, Never> {
    Ok(&self.state)
  }

  #[doc = "Commit a machine step and its work together. On backpressure the caller"]
  #[doc = "can retry the same request after draining work or replenishing credits."]
  pub fn dispatch(
    &mut self,
    request: S::Request,
    credits: &mut EffectCredits,
  ) -> Result<(), Backpressure>
  where
    S: SingleEffectMachine<State = S, Effect = E>,
  {
    self.dispatch_multi::<Queued<S>>(request, credits)
  }

  #[doc = "Keep the initial state and its ordered effects together, including on resume."]
  pub fn initialize_multi<M>(
    input: &M::Input,
    previous: Option<S>,
    credits: &mut EffectCredits,
  ) -> Result<Self, Backpressure>
  where
    M: MultiEffectMachine<State = S, Effect = E>,
  {
    let mut queue = Queue::EMPTY;
    let Ok(mut turn) = Turn::begin(&mut queue, credits);
    let Ok(state) = M::initialize(input, previous, &mut turn);
    turn.finish(credits)?;
    Ok(Self { state, queue })
  }

  #[doc = "Commit all child transitions and effects atomically. A rejected request"]
  #[doc = "leaves the state, previously queued work and credits unchanged."]
  pub fn dispatch_multi<M>(
    &mut self,
    request: M::Request,
    credits: &mut EffectCredits,
  ) -> Result<(), Backpressure>
  where
    M: MultiEffectMachine<State = S, Effect = E>,
  {
    let Ok(mut turn) = Turn::begin(&mut self.queue, credits);
    let Ok(next) = M::handle(self.state, request, &mut turn);
    turn.finish(credits)?;
    self.state = next;
    Ok(())
  }

  #[doc = "For an existing slice, check the whole cost before reading any effects."]
  pub fn commit(
    &mut self,
    proposal: Proposal<'_, S, E>,
    credits: &mut EffectCredits,
  ) -> Result<(), Backpressure>
  where
    E: Copy,
  {
    self.check_capacity(proposal.effects, credits)?;
    let Ok(mut turn) = Turn::begin(&mut self.queue, credits);

    for effect in proposal.effects {
      let Ok(()) = turn.offer(*effect);
    }

    turn.finish(credits)?;
    self.state = proposal.next;

    Ok(())
  }

  fn check_capacity(&self, effects: &[E], credits: &EffectCredits) -> Result<(), Backpressure> {
    let cost = u32::try_from(effects.len()).map_err(|_wide| Backpressure::Credits)?;

    checked_in(cost, ..=credits.0).map_err(|_| Backpressure::Credits)?;
    let Ok(free) = self.queue.free();

    checked_in(u64::from(cost), ..=free).map_err(|_| Backpressure::Queue)?;
    Ok(())
  }

  pub fn next_effect(&mut self) -> Result<Option<E>, Never> {
    self.queue.pop()
  }
}

#[cfg(kani)]
#[path = "../proofs/bounded.rs"]
mod proofs;

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine_contract::Service;
  use console_core_state_machine_refresh::refresh::{
    Effect, Policy, Publish, ReadId, Refresh, Request, State,
  };

  #[test]
  fn a_refresh_publishes_and_reads_again_in_one_turn() -> Result<(), Backpressure> {
    type Reader = Refresh<u8>;
    type Turns = Transitions<State, Effect<u8>, 2>;
    let policy = Policy {
      publish: Publish::Each,
      reading: &[Service::FileSystem],
      publishing: &[],
    };
    let mut credits = EffectCredits(3);
    let mut turns = Turns::initialize_multi::<Reader>(&policy, None, &mut credits)?;
    turns.dispatch_multi::<Reader>(Request::Refresh(ReadId(1)), &mut credits)?;
    turns.dispatch_multi::<Reader>(Request::Refresh(ReadId(2)), &mut credits)?;
    let Ok(&pending) = turns.state();
    let blocked = turns.dispatch_multi::<Reader>(Request::Completed(ReadId(1), 7), &mut credits);
    assert_eq!(blocked, Err(Backpressure::Queue));
    assert_eq!(turns.state(), Ok(&pending));
    assert_eq!(credits, EffectCredits(2));
    let Ok(initial_read) = turns.next_effect();
    assert_eq!(initial_read, Some(Effect::Read(ReadId(1), policy.reading)));
    let Ok(drained) = turns.next_effect();
    assert_eq!(drained, None);

    turns.dispatch_multi::<Reader>(Request::Completed(ReadId(1), 7), &mut credits)?;
    assert_eq!(credits, EffectCredits(0));
    let Ok(published) = turns.next_effect();
    assert_eq!(published, Some(Effect::Publish(policy.publishing, 7)));
    let Ok(next_read) = turns.next_effect();
    assert_eq!(next_read, Some(Effect::Read(ReadId(2), policy.reading)));
    let Ok(empty) = turns.next_effect();
    assert_eq!(empty, None);
    Ok(())
  }

  #[test]
  fn a_full_ring_rejects_replacement_and_wraps_in_arrival_order() {
    let mut queue = Queue::<u8, 3>::EMPTY;

    for value in [1, 2, 3] {
      let pushed = queue.push(value);
      assert_eq!(pushed, Ok(()));
    }

    let refused = queue.push(4);
    assert_eq!(refused, Err(4));
    let Ok(first) = queue.pop();
    assert_eq!(first, Some(1));
    let wrapped = queue.push(4);
    assert_eq!(wrapped, Ok(()));
    let Ok(tail) = queue.tail_mut();
    assert_eq!(tail.as_deref(), Some(&4));

    for expected in [2, 3, 4] {
      let Ok(actual) = queue.pop();
      assert_eq!(actual, Some(expected));
    }

    let Ok(exhausted) = queue.pop();
    assert_eq!(exhausted, None);
    let Ok(empty_tail) = queue.tail_mut();
    assert_eq!(empty_tail, None);
    assert_eq!(queue.free(), Ok(3));
  }

  #[test]
  fn rejection_preserves_the_prior_turn_and_can_be_retried() -> Result<(), Backpressure> {
    let Ok(mut turns) = Transitions::<u8, u8, 2>::starting_with(0);
    let mut credits = EffectCredits(2);
    let first = Proposal {
      next: 1,
      effects: &[10],
    };
    let second = || Proposal {
      next: 2,
      effects: &[20, 30],
    };
    turns.commit(first, &mut credits)?;

    let underfunded = turns.commit(second(), &mut credits);
    assert_eq!(underfunded, Err(Backpressure::Credits));
    assert_eq!(credits, EffectCredits(1));
    assert_eq!(turns.state(), Ok(&1));

    credits = EffectCredits(2);
    let full = turns.commit(second(), &mut credits);
    assert_eq!(full, Err(Backpressure::Queue));
    assert_eq!(credits, EffectCredits(2));
    assert_eq!(turns.state(), Ok(&1));
    let Ok(prior) = turns.next_effect();
    assert_eq!(prior, Some(10));

    turns.commit(second(), &mut credits)?;
    assert_eq!(credits, EffectCredits(0));
    assert_eq!(turns.state(), Ok(&2));
    let Ok(left) = turns.next_effect();
    assert_eq!(left, Some(20));
    let Ok(right) = turns.next_effect();
    assert_eq!(right, Some(30));
    let Ok(empty) = turns.next_effect();
    assert_eq!(empty, None);
    Ok(())
  }

  #[test]
  fn an_empty_turn_needs_neither_credits_nor_queue_space() -> Result<(), Backpressure> {
    let Ok(mut turns) = Transitions::<u8, u8, 0>::starting_with(0);
    let mut credits = EffectCredits(0);
    turns.commit(
      Proposal {
        next: 1,
        effects: &[],
      },
      &mut credits,
    )?;
    assert_eq!(turns.state(), Ok(&1));
    assert_eq!(credits, EffectCredits(0));
    let Ok(effect) = turns.next_effect();
    assert_eq!(effect, None);
    Ok(())
  }

  #[test]
  fn zero_capacity_never_admits_an_event() {
    let mut queue = Queue::<u8, 0>::EMPTY;
    let refused = queue.push(1);
    assert_eq!(refused, Err(1));
    let Ok(item) = queue.pop();
    assert_eq!(item, None);
    let Ok(tail) = queue.tail_mut();
    assert_eq!(tail, None);
  }
}
