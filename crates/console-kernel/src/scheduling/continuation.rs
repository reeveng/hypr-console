//! One serialized owner per stable run slot. Keep its generation across
//! claims and migration. A wake while running must survive a later park.
//! Apply each handoff to the run queue before dispatching from it again.

use super::{RunSlot, RunnableSlots};
use console_core_computer_concepts::Equality;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Core(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
  slot: RunSlot,
  core: Core,
  generation: u64,
}

impl Lease {
  pub fn slot(self) -> Result<RunSlot, Never> {
    Ok(self.slot)
  }

  pub fn core(self) -> Result<Core, Never> {
    Ok(self.core)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
  Clear,
  Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Parked,
  Ready,
  Running { core: Core, wake: Wake },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Continuation {
  slot: RunSlot,
  generation: u64,
  phase: Phase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Claim(Core),
  Wake,
  Park(Lease),
  Yield(Lease),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handoff {
  Enqueue(RunSlot),
  Start(Lease),
  Leave(Lease),
  Requeue(Lease),
  Exhausted(RunSlot),
}

impl EffectDependencies for Handoff {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Scheduler])
  }
}

impl Handoff {
  pub fn update(self, runnable: RunnableSlots) -> Result<RunnableSlots, Never> {
    match self {
      Self::Enqueue(slot) | Self::Requeue(Lease { slot, .. }) => runnable.wake(slot),
      Self::Start(lease) => runnable.park(lease.slot),
      Self::Leave(_) | Self::Exhausted(_) => Ok(runnable),
    }
  }
}

#[doc = "Owner = A stable slot owns one generation and at most one core lease."]
#[doc = "Lifetime = 1 claim until a matching yield or park"]
#[doc = "Cost = 1 handoff per event with one coalesced pending wake"]
#[doc = "Failure = An exhausted generation refuses to start the task."]
#[doc = "Recovery = A wake while running forces a requeue even on park."]
#[doc = "Late events = Release requires the current slot, generation and core."]
#[doc = "Authorize Initialize by run queue owner -> none"]
#[doc = "Authorize Wake by scheduler admitting work -> Enqueue"]
#[doc = "Authorize Claim by dispatcher on an idle core -> Start, Exhausted"]
#[doc = "Authorize Park by running lease holder -> Leave, Requeue"]
#[doc = "Authorize Yield by running lease holder -> Requeue"]
impl SingleEffectMachine for Continuation {
  type Input = RunSlot;
  type State = Self;
  type Request = Event;
  type Effect = Handoff;

  fn initialize(
    slot: &RunSlot,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Handoff>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self {
        slot: *slot,
        generation: 0,
        phase: Phase::Parked,
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, event: Event) -> Result<SingleTransition<Self, Handoff>, Never> {
    let Ok(effect) = match event {
      Event::Wake => state.wake(),
      Event::Claim(core) => state.claim(core),
      Event::Park(lease) => state.release(lease, Wake::Clear),
      Event::Yield(lease) => state.release(lease, Wake::Pending),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Continuation {
  pub fn phase(&self) -> Result<Phase, Never> {
    Ok(self.phase)
  }

  fn wake(&mut self) -> Result<Option<Handoff>, Never> {
    Ok(match &mut self.phase {
      Phase::Parked => {
        self.phase = Phase::Ready;
        Some(Handoff::Enqueue(self.slot))
      }
      Phase::Running { wake, .. } => {
        *wake = Wake::Pending;
        None
      }
      Phase::Ready => None,
    })
  }

  fn claim(&mut self, core: Core) -> Result<Option<Handoff>, Never> {
    match self.phase {
      Phase::Ready => {}
      Phase::Parked | Phase::Running { .. } => return Ok(None),
    }

    let generation = match self.generation.checked_add(1) {
      Some(next) => next,
      None => return Ok(Some(Handoff::Exhausted(self.slot))),
    };
    self.generation = generation;
    self.phase = Phase::Running {
      core,
      wake: Wake::Clear,
    };
    Ok(Some(Handoff::Start(Lease {
      slot: self.slot,
      core,
      generation,
    })))
  }

  fn release(&mut self, reported: Lease, reschedule: Wake) -> Result<Option<Handoff>, Never> {
    let (core, wake) = match self.phase {
      Phase::Running { core, wake } => (core, wake),
      Phase::Ready | Phase::Parked => return Ok(None),
    };
    let owner = Lease {
      slot: self.slot,
      core,
      generation: self.generation,
    };
    Ok(
      match (Equality::from(owner == reported), wake, reschedule) {
        (Equality::Unequal, _, _) => None,
        (Equality::Equal, Wake::Clear, Wake::Clear) => {
          self.phase = Phase::Parked;
          Some(Handoff::Leave(owner))
        }
        (Equality::Equal, Wake::Pending, _) | (Equality::Equal, _, Wake::Pending) => {
          self.phase = Phase::Ready;
          Some(Handoff::Requeue(owner))
        }
      },
    )
  }
}

#[cfg(kani)]
#[path = "../../proofs/parallel_tasks.rs"]
mod parallel_tasks;
