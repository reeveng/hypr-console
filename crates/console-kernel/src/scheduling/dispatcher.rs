//! A serialized dispatcher for the first N run slots, up to RUN_SLOTS.
//! Each slot keeps its own continuation across claims, parks and migration.
//! The selector sees a handoff before choosing from the updated ready set.
//! Drivers must drain accepted handoffs in order before running user code.
//!
//! Use [`crate::events::Transitions`] to commit a request and its handoffs
//! together. Reserve room for one enqueue per newly woken slot, or up to
//! two handoffs for a park or yield. Drain the queue before saving just
//! the dispatcher. Restoring it does not replay outstanding handoffs.

use super::continuation::{Continuation, Core, Event, Handoff, Lease, Phase};
use super::{InvalidRunSlot, RoundRobin, RunSlot, RunnableSlots};
use console_core_computer_concepts::Equality;
use console_core_number_conversion::index;
use console_core_state_machine::{
  EffectCollector, MultiEffectMachine, Never, SingleEffectMachine,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dispatcher<const N: usize> {
  tasks: [Option<Continuation>; N],
  ready: RunnableSlots,
  selector: RoundRobin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Initial {
  pub cursor: RunSlot,
  pub ready: RunnableSlots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  #[doc = "Wake admitted slots in ascending order. Running tasks remember the wake."]
  Wake(RunnableSlots),
  #[doc = "Claim the next runnable task only if this core is idle."]
  Dispatch(Core),
  #[doc = "Release the matching lease, then dispatch on the vacated core."]
  Park(Lease),
  Yield(Lease),
}

#[doc = "Owner = The serialized scheduler owns N continuations and their ready mask."]
#[doc = "Lifetime = 1 turn until handoffs are committed or the request is refused"]
#[doc = "Cost = 64 possible wake handoffs or one N-slot core scan and at most two release and dispatch handoffs"]
#[doc = "Failure = Busy cores reject dispatch and generation exhaustion yields no lease."]
#[doc = "Recovery = Drain committed handoffs before restoring a saved dispatcher."]
#[doc = "Late events = Only the live lease can free a core and trigger redispatch."]
#[doc = "Authorize Initialize by scheduler installing ready slots -> Enqueue"]
#[doc = "Authorize Wake by scheduler with admitted slots -> Enqueue"]
#[doc = "Authorize Dispatch by scheduler selecting a core -> Start, Exhausted"]
#[doc = "Authorize Park by live lease holder -> Leave, Requeue, Start, Exhausted"]
#[doc = "Authorize Yield by live lease holder -> Requeue, Start, Exhausted"]
impl<const N: usize> MultiEffectMachine for Dispatcher<N> {
  type Input = Initial;
  type State = Self;
  type Request = Request;
  type Effect = Handoff;

  fn initialize(
    input: &Initial,
    previous: Option<Self>,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<Self, Never> {
    match previous {
      Some(saved) => return Ok(saved),
      None => {}
    }

    let Ok(selector) = RoundRobin::starting_at(input.cursor);
    let mut state = Self {
      tasks: [None; N],
      ready: RunnableSlots::EMPTY,
      selector,
    };
    let Ok(()) = state.wake(input.ready, effects);
    Ok(state)
  }

  fn handle(
    mut state: Self,
    request: Request,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<Self, Never> {
    let Ok(()) = match request {
      Request::Wake(slots) => state.wake(slots, effects),
      Request::Dispatch(core) => state.dispatch(core, effects),
      Request::Park(lease) => state.release(lease, Event::Park(lease), effects),
      Request::Yield(lease) => state.release(lease, Event::Yield(lease), effects),
    };
    Ok(state)
  }
}

impl<const N: usize> Dispatcher<N> {
  pub fn phase(&self, slot: RunSlot) -> Result<Phase, InvalidRunSlot> {
    let Ok(position) = index(slot.0);

    match self.tasks.get(position) {
      Some(Some(task)) => {
        let Ok(phase) = task.phase();
        Ok(phase)
      }
      Some(None) => Ok(Phase::Parked),
      None => Err(InvalidRunSlot),
    }
  }

  fn wake(
    &mut self,
    mut slots: RunnableSlots,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<(), Never> {
    for _ in 0..slots.0.count_ones() {
      let slot = RunSlot(slots.0.trailing_zeros());
      let Ok(rest) = slots.park(slot);
      slots = rest;
      let Ok(position) = index(slot.0);
      let entry = match self.tasks.get_mut(position) {
        Some(entry) => entry,
        None => break,
      };
      let task = entry.get_or_insert_with(|| {
        let Ok(initial) = Continuation::initialize(&slot, None);
        initial.state
      });
      let Ok(work) = task.observe(Event::Wake);
      let Ok(()) = self.record(work, effects);
    }

    Ok(())
  }

  fn dispatch(
    &mut self,
    core: Core,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<(), Never> {
    for task in self.tasks.iter().flatten() {
      let Ok(phase) = task.phase();

      match phase {
        Phase::Parked | Phase::Ready => {}
        Phase::Running { core: owner, .. } => match Equality::from(owner == core) {
          Equality::Equal => return Ok(()),
          Equality::Unequal => {}
        },
      }
    }

    let Ok(chosen) = self.selector.dispatch(self.ready);
    let slot = match chosen {
      Some(slot) => slot,
      None => return Ok(()),
    };
    let Ok(work) = self.send(slot, Event::Claim(core));
    self.record(work, effects)
  }

  fn release(
    &mut self,
    lease: Lease,
    event: Event,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<(), Never> {
    let Ok(slot) = lease.slot();
    let Ok(work) = self.send(slot, event);

    match work {
      Some(Handoff::Leave(owner) | Handoff::Requeue(owner)) => {
        let Ok(()) = self.record(work, effects);
        let Ok(core) = owner.core();
        self.dispatch(core, effects)
      }
      None | Some(Handoff::Start(_) | Handoff::Exhausted(_) | Handoff::Enqueue(_)) => Ok(()),
    }
  }

  fn send(&mut self, slot: RunSlot, event: Event) -> Result<Option<Handoff>, Never> {
    let Ok(position) = index(slot.0);

    match self.tasks.get_mut(position) {
      Some(Some(task)) => task.observe(event),
      Some(None) | None => Ok(None),
    }
  }

  fn record(
    &mut self,
    work: Option<Handoff>,
    effects: &mut impl EffectCollector<Handoff>,
  ) -> Result<(), Never> {
    match work {
      Some(handoff) => {
        let Ok(next) = handoff.update(self.ready);
        self.ready = next;
        effects.offer(handoff)
      }
      None => Ok(()),
    }
  }
}
