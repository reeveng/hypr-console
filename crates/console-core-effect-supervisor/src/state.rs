//! The supervised attempt state shared by the synchronous and async drivers.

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
  Scheduled { restart: u64, spent: u32 },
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
    match self.attempt.replace(Attempt::Starting) {
      Attempt::Scheduled { restart, spent } => {
        self.budget_used = spent;
        self.restarts = restart;
      }
      Attempt::Starting | Attempt::Ready { .. } => {}
    };

    Ok(())
  }

  pub(crate) fn ready<E>(
    &self,
    at: Duration,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Result<(), Never> {
    match self.attempt.get() {
      Attempt::Scheduled { .. } => return Ok(()),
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

    let (restart, delay) = match self.schedule_restart(elapsed) {
      Ok(scheduled) => scheduled,
      Err(reason) => return Ok(Next::Stop(reason)),
    };

    let Ok(()) = observe(WorkerEvent::Retrying {
      cause,
      delay,
      next_restart: restart,
    });

    Ok(Next::Retry(delay))
  }

  fn schedule_restart(
    &mut self,
    elapsed: impl FnOnce() -> Result<Duration, Never>,
  ) -> Result<(u64, Duration), StopReason> {
    let restart = self
      .restarts
      .checked_add(1)
      .ok_or(StopReason::BudgetExhausted)?;
    let Ok(now) = elapsed();
    let Ok(decision) = self.next_delay(now);
    let delay = match decision {
      Decision::Continue(gap) => gap,
      Decision::Finished => return Err(StopReason::BudgetExhausted),
    };
    let spent = self
      .budget_used
      .checked_add(1)
      .ok_or(StopReason::BudgetExhausted)?;
    self.attempt.set(Attempt::Scheduled { restart, spent });

    Ok((restart, delay))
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
      Attempt::Scheduled { .. } | Attempt::Starting => return Ok(Duration::ZERO),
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

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_failures::{Audience, Classification};
  use console_core_schedules::Schedule;

  struct Disconnected;

  impl Classified for Disconnected {
    fn classification(&self) -> Result<Classification, Never> {
      Ok(Classification {
        recovery: Recovery::Retryable,
        audience: Audience::Internal,
      })
    }
  }

  fn supervision() -> Result<Supervision, Never> {
    let Ok(schedule) = Schedule::exponential(Duration::from_secs(1), Duration::from_secs(4));
    let policy = Supervisor {
      schedule,
      max_restarts: 1,
      steady_after: Duration::from_secs(5),
    };

    Supervision::new(policy, Duration::ZERO)
  }

  #[test]
  fn a_scheduled_attempt_only_spends_the_restart_when_it_begins() {
    let Ok(mut state) = supervision();
    let exit = Exit::Failure(Cause::Fail(Disconnected));
    let Ok(next) = state.ended(&exit, || Ok(Duration::ZERO), &|_| Ok(()));

    assert!(matches!(next, Next::Retry(_)));
    assert_eq!((state.restarts, state.budget_used), (0, 0));

    let Ok(()) = state.ready::<Disconnected>(Duration::ZERO, &|_| Ok(()));

    assert!(matches!(state.outage.get(), Outage::Recovering { .. }));

    let Ok(()) = state.begin();

    assert_eq!((state.restarts, state.budget_used), (1, 1));
  }

  #[test]
  fn exhausted_restart_numbers_cannot_start_an_outage() {
    let Ok(mut state) = supervision();
    state.restarts = u64::MAX;

    let exit = Exit::Failure(Cause::Fail(Disconnected));
    let Ok(next) = state.ended(&exit, || Ok(Duration::ZERO), &|_| Ok(()));

    assert!(matches!(next, Next::Stop(StopReason::BudgetExhausted)));
    assert!(matches!(state.outage.get(), Outage::None));
    assert_eq!(state.budget_used, 0);
  }
}
