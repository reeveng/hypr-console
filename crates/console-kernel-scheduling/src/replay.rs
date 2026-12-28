use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use core::cmp::Ordering;
use core::mem;

use console_core_never::Never;

use crate::{
  Choice, Cores, Energy, EnergyMode, Instant, JobId, MILLICORES_PER_CORE, Power, Runnable,
  Scheduler, SchedulingError, Spending, Statistics, TaskId, Throttle, Utilization,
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

#[derive(Debug, Clone, Copy)]
struct QueueEntry {
  runnable: Runnable,
  latency: Latency,
  left: Duration,
}

#[derive(Debug, Clone, Copy)]
struct OnCore {
  queued: QueueEntry,
  slice: Duration,
}

struct Machine<'w> {
  workload: &'w Workload,
  tasks: BTreeMap<TaskId, &'w Task>,
  now: Instant,
  queue: BTreeMap<TaskId, QueueEntry>,
  cores: BTreeMap<TaskId, OnCore>,
  demand: Utilization,
  spent: BTreeMap<JobId, Energy>,
  window_started: Instant,
  outcome: Outcome,
}

pub fn replay(
  scheduler: &impl Scheduler,
  workload: &Workload,
) -> Result<Outcome, SchedulingError> {
  let mut wakes = workload.wakes.clone();

  wakes.sort_by_key(|wake| (wake.at, wake.task));

  let mut arriving = wakes.as_slice();
  let Ok(mut machine) = Machine::new(workload);
  let ticks = workload
    .until
    .since_boot
    .as_micros()
    .within_limits_divide(TICK.as_micros());

  for _ in 0..ticks {
    machine.step(scheduler, &mut arriving)?;
  }

  let Ok(outcome) = machine.finish();

  Ok(outcome)
}

fn count<T>(of: &BTreeMap<TaskId, T>) -> Result<u32, Never> {
  Ok(match u32::try_from(of.len()) {
    Ok(count) => count,
    Err(_too_large) => u32::MAX,
  })
}

impl<'w> Machine<'w> {
  fn new(workload: &'w Workload) -> Result<Machine<'w>, Never> {
    let start = Instant {
      since_boot: Duration::ZERO,
    };
    let nothing = Energy { microjoules: 0 };

    Ok(Machine {
      workload,
      tasks: workload.tasks.iter().map(|task| (task.id, task)).collect(),
      now: start,
      queue: BTreeMap::new(),
      cores: BTreeMap::new(),
      demand: Utilization { millicores: 0 },
      spent: BTreeMap::new(),
      window_started: start,
      outcome: Outcome {
        cores_awake: Duration::ZERO,
        critical_waiting: Duration::ZERO,
        over_budget: nothing,
      },
    })
  }

  fn step(
    &mut self,
    scheduler: &impl Scheduler,
    arriving: &mut &[Wake],
  ) -> Result<(), SchedulingError> {
    self.arrive(arriving)?;

    let Ok(awake) = self.awake(scheduler);
    let Ok(()) = self.preempt(awake);
    let Ok(()) = self.fill(scheduler, awake);
    let Ok(()) = self.account(awake);
    let Ok(()) = self.run();
    let Ok(()) = self.close_window();

    Ok(())
  }

  fn arrive(&mut self, arriving: &mut &[Wake]) -> Result<(), SchedulingError> {
    let now = self.now;
    let (ready, later) =
      match arriving.split_at_checked(arriving.partition_point(|wake| wake.at <= now)) {
        Some(both) => both,
        None => return Ok(()),
      };

    for &wake in ready {
      self.queued(wake)?;
    }

    *arriving = later;

    Ok(())
  }

  fn queued(&mut self, wake: Wake) -> Result<(), SchedulingError> {
    let task = match self.tasks.get(&wake.task) {
      Some(task) => *task,
      None => return Err(SchedulingError::UnknownTask(wake.task)),
    };

    match self.cores.get_mut(&wake.task) {
      Some(on) => on.queued.left = on.queued.left.within_limits_add(wake.work),
      None => {
        let runnable = Runnable {
          task: task.id,
          job: task.job,
          statistics: task.statistics,
          queued_at: wake.at,
        };
        let queued = self.queue.entry(wake.task).or_insert(QueueEntry {
          runnable,
          latency: task.latency,
          left: Duration::ZERO,
        });

        queued.left = queued.left.within_limits_add(wake.work);
      }
    }

    Ok(())
  }

  fn awake(&mut self, scheduler: &impl Scheduler) -> Result<Cores, Never> {
    let Ok(waiting) = count(&self.queue);
    let Ok(running) = count(&self.cores);
    let present = self.workload.cores;
    let wanted = waiting
      .within_limits_add(running)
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

  fn preempt(&mut self, awake: Cores) -> Result<(), Never> {
    let Ok(running) = count(&self.cores);

    for _ in 0..running.within_limits_subtract(awake.count) {
      match self.cores.pop_last() {
        Some((task, on)) => {
          let Ok(()) = self.requeue(task, on.queued, self.now);
        }
        None => {}
      }
    }

    Ok(())
  }

  fn fill(&mut self, scheduler: &impl Scheduler, awake: Cores) -> Result<(), Never> {
    let Ok(held) = self.throttled_jobs(scheduler);
    let Ok(running) = count(&self.cores);

    for _ in running..awake.count {
      let eligible: Vec<Runnable> = self
        .queue
        .values()
        .reject(|queued| held.contains(&queued.runnable.job))
        .map(|queued| queued.runnable)
        .collect();

      let Ok(choice) = scheduler.pick_next(&eligible);

      let (task, slice) = match choice {
        Choice::Run { task, slice } => (task, slice),
        Choice::Idle => return Ok(()),
      };

      match self.queue.remove(&task) {
        Some(queued) => {
          let _started = self.cores.insert(task, OnCore { queued, slice });
        }
        None => return Ok(()),
      }
    }

    Ok(())
  }

  fn throttled_jobs(&self, scheduler: &impl Scheduler) -> Result<BTreeSet<JobId>, Never> {
    let over = self
      .now
      .since_boot
      .within_limits_subtract(self.window_started.since_boot);

    Ok(
      self
        .workload
        .budgets
        .iter()
        .reject(|budget| {
          let Ok(energy) = self.spent_by(budget.job);
          let Ok(verdict) = scheduler.throttle(Spending { energy, over }, budget.cap);

          verdict != Throttle::Throttled
        })
        .map(|budget| budget.job)
        .collect(),
    )
  }

  fn account(&mut self, awake: Cores) -> Result<(), Never> {
    self.outcome.cores_awake = self
      .outcome
      .cores_awake
      .within_limits_add(TICK.within_limits_multiply(awake.count));

    for queued in self.queue.values() {
      match queued.latency {
        Latency::Critical => {
          self.outcome.critical_waiting = self.outcome.critical_waiting.within_limits_add(TICK)
        }
        Latency::Tolerant => {}
      }
    }

    Ok(())
  }

  fn run(&mut self) -> Result<(), Never> {
    let Ok(charge) = Energy::spent(self.workload.busy_core, TICK);
    let Ok(next) = self.now.after(TICK);
    let running = mem::take(&mut self.cores);

    for (task, mut on) in running {
      let Ok(()) = self.charge(on.queued.runnable.job, charge);

      on.queued.left = on.queued.left.within_limits_subtract(TICK);
      on.slice = on.slice.within_limits_subtract(TICK);

      match (on.queued.left, on.slice) {
        (Duration::ZERO, _) => {}
        (_, Duration::ZERO) => {
          let Ok(()) = self.requeue(task, on.queued, next);
        }
        (_, _) => {
          let _kept = self.cores.insert(task, on);
        }
      }
    }

    self.now = next;

    Ok(())
  }

  fn requeue(&mut self, task: TaskId, mut queued: QueueEntry, at: Instant) -> Result<(), Never> {
    queued.runnable.queued_at = at;

    let _requeued = self.queue.insert(task, queued);

    Ok(())
  }

  fn charge(&mut self, job: JobId, energy: Energy) -> Result<(), Never> {
    let Ok(before) = self.spent_by(job);
    let after = Energy {
      microjoules: before.microjoules.within_limits_add(energy.microjoules),
    };
    let _before = self.spent.insert(job, after);

    Ok(())
  }

  fn spent_by(&self, job: JobId) -> Result<Energy, Never> {
    Ok(match self.spent.get(&job) {
      Some(energy) => *energy,
      None => Energy { microjoules: 0 },
    })
  }

  fn close_window(&mut self) -> Result<(), Never> {
    let elapsed = self
      .now
      .since_boot
      .within_limits_subtract(self.window_started.since_boot);

    match elapsed.cmp(&self.workload.budget_window) {
      Ordering::Equal | Ordering::Greater => self.settle(elapsed),
      Ordering::Less => Ok(()),
    }
  }

  fn settle(&mut self, elapsed: Duration) -> Result<(), Never> {
    let workload = self.workload;

    for budget in &workload.budgets {
      let Ok(allowed) = Energy::spent(budget.cap, elapsed);
      let Ok(spent) = self.spent_by(budget.job);
      let over = spent
        .microjoules
        .within_limits_subtract(allowed.microjoules);
      let total = self.outcome.over_budget.microjoules.within_limits_add(over);

      self.outcome.over_budget = Energy { microjoules: total };
    }

    self.spent.clear();
    self.window_started = self.now;

    Ok(())
  }

  fn finish(mut self) -> Result<Outcome, Never> {
    let elapsed = self
      .now
      .since_boot
      .within_limits_subtract(self.window_started.since_boot);
    let Ok(()) = self.settle(elapsed);

    Ok(self.outcome)
  }
}
