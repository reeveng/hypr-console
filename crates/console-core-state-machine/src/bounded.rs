//! Commit a machine transition and its effects together without allocating.
//! One credit admits one effect. Zero-effect requests can still advance state
//! with a full queue or an empty budget. Rejection preserves the old state,
//! earlier work and credits. The driver owns retrying the original request.
//!
//! Use [`Transitions::dispatch`] for single-effect machines and
//! [`Transitions::dispatch_multi`] for machines that emit a sequence.
//! Drain accepted work with [`Transitions::next_effect`] before executing it.

use crate::{EffectCollector, MultiEffectMachine, Never, Queued, SingleEffectMachine};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_number_conversion::{fixed_index, index};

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

  pub fn push(&mut self, item: T) -> Result<(), T> {
    let Ok(capacity) = fixed_index(N);
    let next = match self.len.cmp(&capacity) {
      core::cmp::Ordering::Less => self.len.within_limits_add(1),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => return Err(item),
    };

    let Ok(tail) = self.slot(self.len);
    let Ok(position) = index(tail);

    match self.slots.get_mut(position) {
      Some(slot @ None) => {
        *slot = Some(item);
        self.len = next;
        Ok(())
      }
      Some(Some(_)) | None => Err(item),
    }
  }

  fn truncate(&mut self, start: u64) -> Result<(), Never> {
    for offset in start..self.len {
      let Ok(slot) = self.slot(offset);
      let Ok(position) = index(slot);

      match self.slots.get_mut(position) {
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
    Ok(self.slots.get_mut(position).and_then(Option::as_mut))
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

        match self.queue.push(effect) {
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

    match credits.0.cmp(&cost) {
      core::cmp::Ordering::Less => return Err(Backpressure::Credits),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    let Ok(free) = self.queue.free();

    match free.cmp(&u64::from(cost)) {
      core::cmp::Ordering::Less => Err(Backpressure::Queue),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Ok(()),
    }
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
  use crate::Service;
  use crate::refresh::{Effect, Policy, Publish, Refresh, Request, State};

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
    turns.dispatch_multi::<Reader>(Request::Refresh, &mut credits)?;
    turns.dispatch_multi::<Reader>(Request::Refresh, &mut credits)?;
    let Ok(&pending) = turns.state();
    assert_eq!(
      turns.dispatch_multi::<Reader>(Request::Completed(7), &mut credits),
      Err(Backpressure::Queue)
    );
    assert_eq!(turns.state(), Ok(&pending));
    assert_eq!(credits, EffectCredits(2));
    assert_eq!(turns.next_effect(), Ok(Some(Effect::Read(policy.reading))));
    assert_eq!(turns.next_effect(), Ok(None));

    turns.dispatch_multi::<Reader>(Request::Completed(7), &mut credits)?;
    assert_eq!(credits, EffectCredits(0));
    assert_eq!(
      turns.next_effect(),
      Ok(Some(Effect::Publish(policy.publishing, 7)))
    );
    assert_eq!(turns.next_effect(), Ok(Some(Effect::Read(policy.reading))));
    assert_eq!(turns.next_effect(), Ok(None));
    Ok(())
  }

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

    assert_eq!(
      turns.commit(second(), &mut credits),
      Err(Backpressure::Credits)
    );
    assert_eq!(credits, EffectCredits(1));
    assert_eq!(turns.state(), Ok(&1));

    credits = EffectCredits(2);
    assert_eq!(
      turns.commit(second(), &mut credits),
      Err(Backpressure::Queue)
    );
    assert_eq!(credits, EffectCredits(2));
    assert_eq!(turns.state(), Ok(&1));
    assert_eq!(turns.next_effect(), Ok(Some(10)));

    turns.commit(second(), &mut credits)?;
    assert_eq!(credits, EffectCredits(0));
    assert_eq!(turns.state(), Ok(&2));
    assert_eq!(turns.next_effect(), Ok(Some(20)));
    assert_eq!(turns.next_effect(), Ok(Some(30)));
    assert_eq!(turns.next_effect(), Ok(None));
    Ok(())
  }

  #[test]
  fn zero_capacity_never_admits_an_event() {
    let mut queue = Queue::<u8, 0>::EMPTY;
    assert_eq!(queue.push(1), Err(1));
    assert_eq!(queue.pop(), Ok(None));
    assert_eq!(queue.tail_mut(), Ok(None));
  }
}
