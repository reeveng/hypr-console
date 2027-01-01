//! One task owns its pending work, queue position and remaining slice.
//! Only a tick produces accounting work, even when it ends the slice.

use super::{Latency, TICK, Task};
use crate::{Instant, JobId, Runnable};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Sleeping,
  Queued { since: Instant, left: Duration },
  Running { slice: Duration, left: Duration },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Execution {
  task: Task,
  pub(super) phase: Phase,
}

pub(super) enum Event {
  Wake { at: Instant, work: Duration },
  Dispatch(Duration),
  Preempt(Instant),
  Tick { end: Instant },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Usage {
  Charge(JobId),
  CriticalWait,
}

impl EffectDependencies for Usage {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Scheduler])
  }
}

#[doc = "Owner = The replay owns one execution per active declared task and charges its job."]
#[doc = "Lifetime = 1 tick of 100 microseconds per accounting request"]
#[doc = "Cost = 1 phase update and at most one usage event"]
#[doc = "Failure = Dispatch and preempt outside their valid phases leave the task unchanged."]
#[doc = "Recovery = Slice exhaustion requeues pending work and a wake can reactivate a sleeping task."]
#[doc = "Late events = Only the ordered replay driver advances time and it attributes each tick before the next."]
#[doc = "Authorize Initialize by replay driver -> none"]
#[doc = "Authorize Wake by validated workload -> none"]
#[doc = "Authorize Dispatch by scheduler -> none"]
#[doc = "Authorize Preempt by core allocator -> none"]
#[doc = "Authorize Tick by replay clock -> Charge, CriticalWait"]
impl SingleEffectMachine for Execution {
  type Input = Task;
  type State = Self;
  type Request = Event;
  type Effect = Usage;

  fn initialize(
    task: &Task,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Usage>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self {
        task: *task,
        phase: Phase::Sleeping,
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, event: Event) -> Result<SingleTransition<Self, Usage>, Never> {
    let Ok(phase) = match (state.phase, event) {
      (_, Event::Tick { end }) => return state.tick(end),
      (before, Event::Wake { at, work }) => before.wake(at, work),
      (Phase::Queued { left, .. }, Event::Dispatch(slice)) => Ok(Phase::Running { left, slice }),
      (Phase::Running { left, .. }, Event::Preempt(since)) => Ok(Phase::Queued { left, since }),
      (unchanged, Event::Dispatch(_) | Event::Preempt(_)) => Ok(unchanged),
    };
    Ok(SingleTransition {
      state: Self { phase, ..state },
      effect: None,
    })
  }
}

impl Phase {
  fn after_tick(end: Instant, left: Duration, slice: Duration) -> Result<Self, Never> {
    let remaining = left.within_limits_subtract(TICK);
    let budget = slice.within_limits_subtract(TICK);
    Ok(match (remaining, budget) {
      (Duration::ZERO, _) => Self::Sleeping,
      (_, Duration::ZERO) => Self::Queued {
        since: end,
        left: remaining,
      },
      (_, _) => Self::Running {
        slice: budget,
        left: remaining,
      },
    })
  }

  fn wake(self, at: Instant, work: Duration) -> Result<Self, Never> {
    Ok(match self {
      Self::Sleeping => Self::Queued {
        since: at,
        left: work,
      },
      Self::Queued { since, left } => Self::Queued {
        since,
        left: left.within_limits_add(work),
      },
      Self::Running { slice, left } => Self::Running {
        slice,
        left: left.within_limits_add(work),
      },
    })
  }
}

impl Execution {
  pub(super) fn runnable(&self) -> Result<Option<Runnable>, Never> {
    Ok(match self.phase {
      Phase::Queued { since, .. } => Some(Runnable {
        task: self.task.id,
        job: self.task.job,
        statistics: self.task.statistics,
        queued_at: since,
      }),
      Phase::Sleeping | Phase::Running { .. } => None,
    })
  }

  fn tick(mut self, end: Instant) -> Result<SingleTransition<Self, Usage>, Never> {
    let effect = match (self.phase, self.task.latency) {
      (Phase::Running { slice, left }, _) => {
        let Ok(next) = Phase::after_tick(end, left, slice);
        self.phase = next;
        Some(Usage::Charge(self.task.job))
      }
      (Phase::Queued { .. }, Latency::Critical) => Some(Usage::CriticalWait),
      (Phase::Sleeping, _) | (Phase::Queued { .. }, Latency::Tolerant) => None,
    };
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Frequency, Statistics, TaskId};

  const TASK: Task = Task {
    id: TaskId(5),
    job: JobId(9),
    latency: Latency::Critical,
    statistics: Statistics {
      average_runtime: TICK,
      wakes_others: Frequency { per_second: 1 },
      waits: Frequency { per_second: 1 },
    },
  };

  #[test]
  fn preemption_and_slice_expiry_requeue_at_their_own_boundaries() {
    let at = Instant {
      since_boot: Duration::ZERO,
    };
    let Ok(one) = at.after(TICK);
    let Ok(two) = one.after(TICK);
    let work = Duration::from_micros(300);
    let Ok(start) = Execution::initialize(&TASK, None);
    let mut task = start.state;
    assert_eq!(task.observe(Event::Wake { at, work }), Ok(None));
    assert_eq!(task.observe(Event::Dispatch(work)), Ok(None));
    assert_eq!(
      task.observe(Event::Tick { end: one }),
      Ok(Some(Usage::Charge(TASK.job)))
    );
    assert_eq!(task.observe(Event::Preempt(one)), Ok(None));
    assert_eq!(
      task.observe(Event::Wake {
        at: two,
        work: TICK
      }),
      Ok(None)
    );
    assert_eq!(
      task.phase,
      Phase::Queued {
        since: one,
        left: work
      }
    );
    assert_eq!(
      task.observe(Event::Tick { end: two }),
      Ok(Some(Usage::CriticalWait))
    );

    let Ok(three) = two.after(TICK);
    assert_eq!(task.observe(Event::Dispatch(TICK)), Ok(None));
    assert_eq!(
      task.observe(Event::Tick { end: three }),
      Ok(Some(Usage::Charge(TASK.job)))
    );
    assert_eq!(
      task.phase,
      Phase::Queued {
        since: three,
        left: Duration::from_micros(200)
      }
    );
  }
}
