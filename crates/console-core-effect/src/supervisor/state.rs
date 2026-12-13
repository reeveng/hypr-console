//! The supervised attempt state shared by the synchronous and async drivers.

use console_core_time::Duration;
use core::{cell::Cell, cmp::Ordering};

use console_core_never::Never;
use console_core_schedules::{Decision, Driver, Elapsed};

use super::{StopReason, Supervisor, WorkerEvent};
use crate::{Cause, Classified, Exit, Recovery};

pub(crate) enum Next {
  Retry(Duration),
  Stop(StopReason),
}

#[derive(Clone, Copy)]
enum Outage {
  None,
  Recovering { since: Duration },
}

#[derive(Clone, Copy)]
enum Attempt {
  Starting,
  Ready { since: Duration },
}

pub(crate) struct Supervision {
  policy: Supervisor,
  driver: Driver,
  began: Duration,
  budget_used: u32,
  restarts: u64,
  outage: Cell<Outage>,
  attempt: Cell<Attempt>,
}

impl Supervision {
  pub(crate) fn new(policy: Supervisor, began: Duration) -> Result<Self, Never> {
    let Ok(driver) = policy.schedule.driver();

    Ok(Self {
      policy,
      driver,
      began,
      budget_used: 0,
      restarts: 0,
      outage: Cell::new(Outage::None),
      attempt: Cell::new(Attempt::Starting),
    })
  }

  pub(crate) fn begin(&mut self) -> Result<(), Never> {
    self.attempt.set(Attempt::Starting);

    match self.outage.get() {
      Outage::Recovering { .. } => {
        self.budget_used = self.budget_used.saturating_add(1);
        self.restarts = self.restarts.saturating_add(1);
      }
      Outage::None => {}
    };

    Ok(())
  }

  pub(crate) fn ready<E>(
    &self,
    at: Duration,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<(), Never> {
    match self.attempt.get() {
      Attempt::Starting => self.attempt.set(Attempt::Ready { since: at }),
      Attempt::Ready { .. } => {}
    };

    match self.outage.replace(Outage::None) {
      Outage::Recovering { since } => observe(WorkerEvent::Recovered {
        restarts: self.restarts,
        at,
        outage: at.saturating_sub(since),
      }),
      Outage::None => Ok(()),
    }
  }

  pub(crate) fn ended<E: Classified>(
    &mut self,
    exit: &Exit<(), E>,
    elapsed: impl FnOnce() -> Duration,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<Next, Never> {
    let retryable = match exit {
      Exit::Success(()) => return Ok(Next::Stop(StopReason::Completed)),
      Exit::Failure(Cause::Interrupt) => return Ok(Next::Stop(StopReason::Interrupted)),
      Exit::Failure(Cause::Die(_) | Cause::Sequential(_, _)) => {
        return Ok(Next::Stop(StopReason::Fatal));
      }
      Exit::Failure(cause @ Cause::Fail(fault)) => {
        let Ok(classification) = fault.classification();

        match classification.recovery {
          Recovery::Fatal => return Ok(Next::Stop(StopReason::Fatal)),
          Recovery::Retryable => cause,
        }
      }
    };

    let now = elapsed();
    let uptime = match self.attempt.get() {
      Attempt::Starting => Duration::ZERO,
      Attempt::Ready { since } => {
        let uptime = now.saturating_sub(since);

        match uptime.cmp(&self.policy.steady_after) {
          Ordering::Greater | Ordering::Equal => {
            let Ok(reset) = self.policy.schedule.driver();
            self.driver = reset;
            self.budget_used = 0;
            self.began = now;
          }
          Ordering::Less => {}
        };

        uptime
      }
    };

    match ::core::cmp::PartialOrd::partial_cmp(&(self.budget_used), &(self.policy.max_restarts)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        return Ok(Next::Stop(StopReason::BudgetExhausted));
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let Ok(decision) = self.driver.next(Elapsed {
      total: now.saturating_sub(self.began),
      this_try: uptime,
    });
    let delay = match decision {
      Decision::Continue(gap) => gap,
      Decision::Finished => return Ok(Next::Stop(StopReason::BudgetExhausted)),
    };

    match self.outage.get() {
      Outage::None => self.outage.set(Outage::Recovering { since: now }),
      Outage::Recovering { .. } => {}
    };

    let Ok(()) = observe(WorkerEvent::Retrying {
      cause: retryable,
      delay,
      next_restart: self.restarts.saturating_add(1),
    });

    Ok(Next::Retry(delay))
  }

  pub(crate) fn stopped<E>(
    &self,
    exit: &Exit<(), E>,
    reason: StopReason,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<(), Never> {
    observe(WorkerEvent::Stopped {
      exit,
      restarts: self.restarts,
      reason,
    })
  }
}
