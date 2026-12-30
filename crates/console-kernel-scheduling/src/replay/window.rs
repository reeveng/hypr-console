//! Energy belongs to one accounting window. Closing it hands the driver
//! the finished totals and starts the next window before any cap is applied.

use super::JobBudget;
use crate::{Energy, Instant, JobId, SchedulingError, Spending};
use alloc::collections::BTreeMap;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};
use core::cmp::Ordering;

pub(super) struct Ledger<'w> {
  window: Window,
  budgets: &'w [JobBudget],
  over_budget: Result<Energy, SchedulingError>,
}

impl<'w> Ledger<'w> {
  pub(super) fn open(period: Duration, budgets: &'w [JobBudget]) -> Result<Self, Never> {
    let Ok(start) = Window::initialize(&period, None);
    Ok(Self {
      window: start.state,
      budgets,
      over_budget: Ok(Energy { microjoules: 0 }),
    })
  }

  pub(super) fn total(&self) -> Result<Energy, SchedulingError> {
    self.over_budget
  }

  pub(super) fn record(&mut self, event: Event) -> Result<(), SchedulingError> {
    let earlier = self.total()?;
    let Ok(effect) = Window::apply_to(&mut self.window, event);
    let settlement = match effect {
      Some(closed) => closed,
      None => return Ok(()),
    };
    self.over_budget = settlement.accumulate(self.budgets, earlier);
    self.over_budget.map(|_| ())
  }

  pub(super) fn spending(&self, job: JobId, now: Instant) -> Result<Spending, Never> {
    let Ok(energy) = spent_by(&self.window.spent, job);
    Ok(Spending {
      energy,
      over: now.since_boot.within_limits_subtract(self.window.opened),
    })
  }
}

#[derive(Default)]
struct Window {
  period: Duration,
  opened: Duration,
  spent: BTreeMap<JobId, Energy>,
}

pub(super) enum Event {
  Charge(JobId, Energy),
  Advance(Instant),
  Finish(Instant),
}

enum Settlement {
  Overflow,
  Closed {
    elapsed: Duration,
    spent: BTreeMap<JobId, Energy>,
  },
}

impl EffectDependencies for Settlement {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Overflow => &[],
      Self::Closed { .. } => &[Service::Scheduler],
    })
  }
}

#[doc = "Owner = The replay owns one spending table keyed by job for the open window."]
#[doc = "Lifetime = 1 accounting period or the shorter remaining replay horizon"]
#[doc = "Cost = 1 job update or transfer of the table per request"]
#[doc = "Failure = Overflow leaves the last valid charge intact and stops replay."]
#[doc = "Recovery = Settlement transfers the closed table before any new charge can be applied."]
#[doc = "Late events = The driver serializes charges and consumes each settlement once."]
#[doc = "Authorize Initialize by workload owner -> none"]
#[doc = "Authorize Charge by task execution for its own job -> Overflow"]
#[doc = "Authorize Advance by replay clock -> Closed"]
#[doc = "Authorize Finish by replay driver at the horizon -> Closed"]
impl SingleEffectMachine for Window {
  type Input = Duration;
  type State = Self;
  type Request = Event;
  type Effect = Settlement;

  fn initialize(
    period: &Duration,
    previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Settlement>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self {
        period: *period,
        ..Self::default()
      },
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(mut state: Self, event: Event) -> Result<SingleTransition<Self, Settlement>, Never> {
    let effect = match event {
      Event::Charge(job, amount) => {
        let spent = state.spent.entry(job).or_insert(Energy { microjoules: 0 });

        match spent.microjoules.checked_add(amount.microjoules) {
          Some(total) => {
            spent.microjoules = total;
            None
          }
          None => Some(Settlement::Overflow),
        }
      }
      Event::Advance(now) => {
        let elapsed = now.since_boot.within_limits_subtract(state.opened);

        match elapsed.cmp(&state.period) {
          Ordering::Less => None,
          Ordering::Equal | Ordering::Greater => {
            let Ok(settled) = state.close(now);
            Some(settled)
          }
        }
      }
      Event::Finish(now) => {
        let Ok(settled) = state.close(now);
        Some(settled)
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Window {
  fn close(&mut self, now: Instant) -> Result<Settlement, Never> {
    let elapsed = now.since_boot.within_limits_subtract(self.opened);
    self.opened = now.since_boot;
    Ok(Settlement::Closed {
      elapsed,
      spent: core::mem::take(&mut self.spent),
    })
  }
}

fn spent_by(spent: &BTreeMap<JobId, Energy>, job: JobId) -> Result<Energy, Never> {
  Ok(match spent.get(&job) {
    Some(energy) => *energy,
    None => Energy { microjoules: 0 },
  })
}

impl Settlement {
  fn accumulate(self, budgets: &[JobBudget], earlier: Energy) -> Result<Energy, SchedulingError> {
    let (elapsed, ledger) = match self {
      Self::Closed { elapsed, spent } => (elapsed, spent),
      Self::Overflow => return Err(SchedulingError::EnergyOverflow),
    };
    let mut microjoules = earlier.microjoules;

    for budget in budgets {
      let Ok(allowed) = Energy::spent(budget.cap, elapsed);
      let Ok(spent) = spent_by(&ledger, budget.job);
      let over = spent
        .microjoules
        .within_limits_subtract(allowed.microjoules);
      let combined = microjoules
        .checked_add(over)
        .ok_or(SchedulingError::EnergyOverflow)?;
      microjoules = combined;
    }

    Ok(Energy { microjoules })
  }
}
