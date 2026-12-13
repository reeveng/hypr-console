//! Runs one worker attempt at a time and observes its recovery and termination.

use console_core_time::Duration;

use console_core_never::Never;

use crate::{Cause, Classified, Exit, Schedule, Wait};

pub(crate) mod state;
use state::{Next, Supervision};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Supervisor {
  pub schedule: Schedule,
  pub max_restarts: u32,
  pub steady_after: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
  Completed,
  Interrupted,
  Fatal,
  BudgetExhausted,
}

#[derive(Debug)]
pub enum WorkerEvent<'a, E> {
  Retrying {
    cause: &'a Cause<E>,
    delay: Duration,
    next_restart: u64,
  },
  Recovered {
    restarts: u64,
    at: Duration,
    outage: Duration,
  },
  Stopped {
    exit: &'a Exit<(), E>,
    restarts: u64,
    reason: StopReason,
  },
}

impl Supervisor {
  #[doc = "Runs inside the caller's scope. An attempt must release its resources before returning.\n\
           `wait` must observe interruption even for a zero delay, which checks for stop before each attempt.\n\
           Calling `ready` reports recovery once. Being ready for `steady_after` replenishes the budget."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "Exit retains the terminal cause for the owner of the supervised worker"
    )
  )]
  pub fn run<C, E: Classified>(
    self,
    context: &mut C,
    elapsed: impl Fn() -> Result<Duration, Never>,
    mut attempt: impl FnMut(&mut C, &dyn Fn() -> Result<(), Never>) -> Exit<(), E>,
    mut wait: impl FnMut(&mut C, Duration) -> Result<Wait, E>,
    observe: impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Exit<(), E> {
    let Ok(began) = elapsed();
    let Ok(mut supervision) = Supervision::new(self, began);
    let mut delay = Duration::ZERO;

    #[cfg_attr(
      dylint_lib = "explicit054_no_loop",
      expect(
        explicit054_no_loop,
        reason = "each failed attempt spends a restart budget and both the work and backoff can stop"
      )
    )]
    let (exit, reason) = loop {
      let waited = match (wait(context, delay), delay.is_zero().then_some(())) {
        (Ok(Wait::Elapsed), None) => wait(context, Duration::ZERO),
        (result, _) => result,
      };

      match waited {
        Ok(Wait::Elapsed) => {}
        Ok(Wait::Interrupted) => {
          break (Exit::Failure(Cause::Interrupt), StopReason::Interrupted);
        }
        Err(fault) => break (Exit::Failure(Cause::Fail(fault)), StopReason::Fatal),
      }

      let Ok(()) = supervision.begin();
      let ended = attempt(context, &|| {
        let Ok(now) = elapsed();
        supervision.ready(now, &observe)
      });
      let now = || {
        let Ok(at) = elapsed();
        at
      };

      let Ok(next) = supervision.ended(&ended, now, &observe);

      match next {
        Next::Retry(gap) => delay = gap,
        Next::Stop(reason) => break (ended, reason),
      }
    };

    let Ok(()) = supervision.stopped(&exit, reason, &observe);
    exit
  }
}
