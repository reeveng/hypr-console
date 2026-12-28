//! The supervised attempt state shared by the synchronous and async drivers.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::{Duration, DurationArithmetic};
use core::{cell::Cell, cmp::Ordering};

use console_core_never::Never;
use console_core_schedules::{Decision, Driver, Elapsed};

use super::{StopReason, Supervisor, WorkerEvent};
use crate::{Cause, Classified, Exit, Recovery};

pub(crate) enum Next {
  Retry(Duration),
  Stop(StopReason),
}

fn retryable<E: Classified>(exit: &Exit<(), E>) -> Result<&Cause<E>, StopReason> {
  match exit {
    Exit::Success(()) => Err(StopReason::Completed),
    Exit::Failure(Cause::Interrupt) => Err(StopReason::Interrupted),
    Exit::Failure(Cause::Die(_) | Cause::Sequential(_, _)) => Err(StopReason::Fatal),
    Exit::Failure(cause @ Cause::Fail(fault)) => {
      let Ok(classification) = fault.classification();
      (classification.recovery == Recovery::Retryable)
        .then_some(cause)
        .ok_or(StopReason::Fatal)
    }
  }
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
        self.budget_used = self.budget_used.within_limits_add(1);
        self.restarts = self.restarts.within_limits_add(1);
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
        outage: at.within_limits_subtract(since),
      }),
      Outage::None => Ok(()),
    }
  }

  pub(crate) fn ended<E: Classified>(
    &mut self,
    exit: &Exit<(), E>,
    elapsed: impl FnOnce() -> Result<Duration, Never>,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<Next, Never> {
    let cause = match retryable(exit) {
      Ok(cause) => cause,
      Err(reason) => return Ok(Next::Stop(reason)),
    };

    let Ok(now) = elapsed();
    let Ok(decision) = self.next_delay(now);
    let delay = match decision {
      Decision::Continue(gap) => gap,
      Decision::Finished => return Ok(Next::Stop(StopReason::BudgetExhausted)),
    };

    let Ok(()) = observe(WorkerEvent::Retrying {
      cause,
      delay,
      next_restart: self.restarts.within_limits_add(1),
    });

    Ok(Next::Retry(delay))
  }

  fn next_delay(&mut self, now: Duration) -> Result<Decision, Never> {
    let Ok(uptime) = self.uptime(now);

    match self.budget_used.cmp(&self.policy.max_restarts) {
      Ordering::Greater | Ordering::Equal => return Ok(Decision::Finished),
      Ordering::Less => {}
    }

    let Ok(decision) = self.driver.next(Elapsed {
      total: now.within_limits_subtract(self.began),
      this_try: uptime,
    });

    match (decision, self.outage.get()) {
      (Decision::Continue(_), Outage::None) => self.outage.set(Outage::Recovering { since: now }),
      (Decision::Finished, _) | (_, Outage::Recovering { .. }) => {}
    }

    Ok(decision)
  }

  fn uptime(&mut self, now: Duration) -> Result<Duration, Never> {
    let since = match self.attempt.get() {
      Attempt::Starting => return Ok(Duration::ZERO),
      Attempt::Ready { since } => since,
    };
    let uptime = now.within_limits_subtract(since);

    match uptime.cmp(&self.policy.steady_after) {
      Ordering::Greater | Ordering::Equal => {
        let Ok(reset) = self.policy.schedule.driver();
        self.driver = reset;
        self.budget_used = 0;
        self.began = now;
      }
      Ordering::Less => {}
    }

    Ok(uptime)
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
