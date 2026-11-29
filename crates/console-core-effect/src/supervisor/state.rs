//! The supervised attempt state shared by the synchronous and async drivers.

use core::cell::Cell;
use core::time::Duration;

use console_core_never::Never;
use console_core_schedules::{Decision, Driver, Elapsed};

use super::{StopReason, Supervisor, WorkerEvent};
use crate::{Cause, Classified, Exit, Recovery};

pub(crate) enum Next {
  Retry(Duration),
  Stop(StopReason),
}

pub(crate) struct Supervision {
  policy: Supervisor,
  driver: Driver,
  began: Duration,
  budget_used: u32,
  restarts: u64,
  outage_since: Cell<Option<Duration>>,
  ready_since: Cell<Option<Duration>>,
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
      outage_since: Cell::new(None),
      ready_since: Cell::new(None),
    })
  }

  pub(crate) fn begin(&mut self) -> Result<(), Never> {
    self.ready_since.set(None);

    match self.outage_since.get() {
      Some(_) => {
        self.budget_used = self.budget_used.saturating_add(1);
        self.restarts = self.restarts.saturating_add(1);
      }
      None => {}
    }

    Ok(())
  }

  pub(crate) fn ready<E>(
    &self,
    at: Duration,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<(), Never> {
    self.ready_since.set(self.ready_since.get().or(Some(at)));

    match self.outage_since.take() {
      Some(lost) => observe(WorkerEvent::Recovered {
        restarts: self.restarts,
        at,
        outage: at.saturating_sub(lost),
      }),
      None => Ok(()),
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
    let uptime = match self.ready_since.get() {
      Some(connected) => now.saturating_sub(connected),
      None => Duration::ZERO,
    };

    match (self.ready_since.get().is_some() && uptime >= self.policy.steady_after).then_some(()) {
      Some(()) => {
        let Ok(reset) = self.policy.schedule.driver();
        self.driver = reset;
        self.budget_used = 0;
        self.began = now;
      }
      None => {}
    }

    match (self.budget_used >= self.policy.max_restarts).then_some(()) {
      Some(()) => return Ok(Next::Stop(StopReason::BudgetExhausted)),
      None => {}
    }

    let Ok(decision) = self.driver.next(Elapsed {
      total: now.saturating_sub(self.began),
      this_try: uptime,
    });
    let delay = match decision {
      Decision::Continue(gap) => gap,
      Decision::Finished => return Ok(Next::Stop(StopReason::BudgetExhausted)),
    };
    self.outage_since.set(self.outage_since.get().or(Some(now)));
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
