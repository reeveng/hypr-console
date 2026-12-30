//! The replay driver orders wakes and asks the selected policy which tasks
//! to run. Each task and the accounting window advance independently.

mod execution;
mod window;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
pub use execution::Phase;
use execution::{Event, Execution, Usage};
use window::Ledger;

use console_core_never::Never;

use crate::{
  Choice, Cores, Energy, EnergyMode, Instant, JobId, MILLICORES_PER_CORE, Power, Runnable,
  Scheduler, SchedulingError, Statistics, TaskId, Throttle, Utilization,
};

const TICK: Duration = Duration::from_micros(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Latency {
  Critical,
  Tolerant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Task {
  pub id: TaskId,
  pub job: JobId,
  pub statistics: Statistics,
  pub latency: Latency,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wake {
  pub at: Instant,
  pub task: TaskId,
  pub work: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobBudget {
  pub job: JobId,
  pub cap: Power,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workload {
  pub tasks: Vec<Task>,
  pub wakes: Vec<Wake>,
  pub budgets: Vec<JobBudget>,
  pub cores: Cores,
  pub mode: EnergyMode,
  pub busy_core: Power,
  pub budget_window: Duration,
  pub until: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
  pub cores_awake: Duration,
  pub critical_waiting: Duration,
  pub over_budget: Energy,
}

#[doc = "An independent scheduler replay. Inspect a task between ticks with phase, or run the rest with finish."]
pub struct Replay<'w> {
  workload: &'w Workload,
  tasks: BTreeMap<TaskId, &'w Task>,
  arriving: Vec<Wake>,
  remaining: u128,
  now: Instant,
  active: BTreeMap<TaskId, Execution>,
  demand: Utilization,
  ledger: Ledger<'w>,
  cores_awake: Duration,
  critical_waiting: Duration,
}

pub fn replay(
  scheduler: &impl Scheduler,
  workload: &Workload,
) -> Result<Outcome, SchedulingError> {
  let Ok(run) = Replay::new(workload);
  run.finish(scheduler)
}

fn count<T>(of: &BTreeMap<TaskId, T>) -> Result<u32, Never> {
  console_core_number_conversion::fitted(of.len())
}

impl<'w> Replay<'w> {
  pub fn new(workload: &'w Workload) -> Result<Self, Never> {
    let mut wakes = workload.wakes.clone();
    wakes.sort_by_key(|wake| (wake.at, wake.task));
    wakes.reverse();
    let remaining = workload
      .until
      .since_boot
      .as_micros()
      .within_limits_divide(TICK.as_micros());
    let Ok(ledger) = Ledger::open(workload.budget_window, &workload.budgets);
    Ok(Self {
      workload,
      tasks: workload.tasks.iter().map(|task| (task.id, task)).collect(),
      arriving: wakes,
      remaining,
      now: Instant {
        since_boot: Duration::ZERO,
      },
      active: BTreeMap::new(),
      demand: Utilization { millicores: 0 },
      ledger,
      cores_awake: Duration::ZERO,
      critical_waiting: Duration::ZERO,
    })
  }

  pub fn phase(&self, task: TaskId) -> Result<Phase, SchedulingError> {
    let _accounted = self.ledger.total()?;

    match self.active.get(&task) {
      Some(execution) => Ok(execution.phase),
      None => self
        .tasks
        .get(&task)
        .map(|_| Phase::Sleeping)
        .ok_or(SchedulingError::UnknownTask(task)),
    }
  }

  #[doc = "Advance one complete 100-microsecond tick. At the horizon no policy or task runs."]
  #[doc = "An accounting overflow ends this replay. No partial phase or result can be observed afterwards."]
  pub fn step(&mut self, scheduler: &impl Scheduler) -> Result<Option<Instant>, SchedulingError> {
    let _accounted = self.ledger.total()?;

    match self.remaining {
      0 => return Ok(None),
      1.. => {}
    }

    self.arrive()?;
    let Ok(awake) = self.awake(scheduler);
    let Ok(free) = self.preempt(awake);
    let Ok(()) = self.fill(scheduler, free);
    self.run(awake)?;
    self.ledger.record(window::Event::Advance(self.now))?;
    self.remaining = self.remaining.within_limits_subtract(1);
    Ok(Some(self.now))
  }

  #[doc = "Run the remaining ticks and settle the final partial energy window once."]
  pub fn finish(mut self, scheduler: &impl Scheduler) -> Result<Outcome, SchedulingError> {
    for _ in 0..self.remaining {
      let _advanced = self.step(scheduler)?;
    }

    self.ledger.record(window::Event::Finish(self.now))?;
    let over_budget = self.ledger.total()?;
    Ok(Outcome {
      cores_awake: self.cores_awake,
      critical_waiting: self.critical_waiting,
      over_budget,
    })
  }

  fn arrive(&mut self) -> Result<(), SchedulingError> {
    let wakes = self.arriving.as_slice();
    let (later, ready) =
      match wakes.split_at_checked(wakes.partition_point(|wake| wake.at > self.now)) {
        Some(batch) => batch,
        None => return Ok(()),
      };

    self.validate_batch(ready)?;

    for wake in ready.iter().rev() {
      let task = self
        .tasks
        .get(&wake.task)
        .ok_or(SchedulingError::UnknownTask(wake.task))?;
      let execution = self.active.entry(wake.task).or_insert_with(|| {
        let Ok(start) = Execution::initialize(task, None);
        start.state
      });
      let Ok(_silent) = execution.observe(Event::Wake {
        at: wake.at,
        work: wake.work,
      });
    }

    self.arriving.truncate(later.len());
    Ok(())
  }

  #[doc = "Reject the whole tick before waking any task so a retry cannot add work twice."]
  fn validate_batch(&self, ready: &[Wake]) -> Result<(), SchedulingError> {
    for wake in ready.iter().rev() {
      let _declared = self
        .tasks
        .get(&wake.task)
        .ok_or(SchedulingError::UnknownTask(wake.task))?;
    }

    Ok(())
  }

  fn awake(&mut self, scheduler: &impl Scheduler) -> Result<Cores, Never> {
    let Ok(active) = count(&self.active);
    let present = self.workload.cores;
    let wanted = active
      .min(present.count)
      .within_limits_multiply(MILLICORES_PER_CORE);
    let smoothed = self
      .demand
      .millicores
      .within_limits_multiply(3)
      .within_limits_add(wanted)
      .within_limits_divide(4);

    self.demand = Utilization {
      millicores: smoothed,
    };

    scheduler.cores_awake(self.demand, self.workload.mode, present)
  }

  fn preempt(&mut self, awake: Cores) -> Result<u32, Never> {
    let mut free = awake.count;

    for execution in self.active.values_mut() {
      match (execution.phase, free) {
        (Phase::Running { .. }, 0) => {
          let Ok(_silent) = execution.observe(Event::Preempt(self.now));
        }
        (Phase::Running { .. }, 1..) => free = free.within_limits_subtract(1),
        (Phase::Queued { .. } | Phase::Sleeping, _) => {}
      }
    }

    Ok(free)
  }

  fn fill(&mut self, scheduler: &impl Scheduler, free: u32) -> Result<(), Never> {
    let Ok(held) = self.throttled_jobs(scheduler);

    for _ in 0..free {
      let eligible: Vec<Runnable> = self
        .active
        .values()
        .flat_map(|execution| {
          let Ok(runnable) = execution.runnable();
          runnable
        })
        .reject(|runnable| held.contains(&runnable.job))
        .collect();
      let Ok(choice) = scheduler.pick_next(&eligible);
      let (task, slice) = match choice {
        Choice::Run { task, slice } => (task, slice),
        Choice::Idle => return Ok(()),
      };
      let execution = match self.active.get_mut(&task) {
        Some(
          queued @ Execution {
            phase: Phase::Queued { .. },
            ..
          },
        ) => queued,
        Some(_) | None => return Ok(()),
      };
      let Ok(_silent) = execution.observe(Event::Dispatch(slice));
    }

    Ok(())
  }

  fn throttled_jobs(&self, scheduler: &impl Scheduler) -> Result<BTreeSet<JobId>, Never> {
    Ok(
      self
        .workload
        .budgets
        .iter()
        .reject(|budget| {
          let Ok(spending) = self.ledger.spending(budget.job, self.now);
          let Ok(verdict) = scheduler.throttle(spending, budget.cap);
          verdict != Throttle::Throttled
        })
        .map(|budget| budget.job)
        .collect(),
    )
  }

  fn run(&mut self, awake: Cores) -> Result<(), SchedulingError> {
    self.cores_awake = self
      .cores_awake
      .within_limits_add(TICK.within_limits_multiply(awake.count));
    let Ok(charge) = Energy::spent(self.workload.busy_core, TICK);
    let Ok(end) = self.now.after(TICK);

    for execution in self.active.values_mut() {
      let Ok(effect) = execution.observe(Event::Tick { end });

      match effect {
        Some(Usage::Charge(job)) => {
          self.ledger.record(window::Event::Charge(job, charge))?;
        }
        Some(Usage::CriticalWait) => {
          self.critical_waiting = self.critical_waiting.within_limits_add(TICK);
        }
        None => {}
      }
    }

    self
      .active
      .retain(|_, execution| execution.phase != Phase::Sleeping);
    self.now = end;
    Ok(())
  }
}
