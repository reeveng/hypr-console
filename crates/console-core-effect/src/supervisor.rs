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

impl StopReason {
  pub(crate) fn during_wait<E>(cause: &Cause<E>) -> Result<Self, Never> {
    Ok(match cause {
      Cause::Interrupt => Self::Interrupted,
      Cause::Fail(_) | Cause::Die(_) | Cause::Sequential(_, _) => Self::Fatal,
    })
  }
}

pub trait Worker<E> {
  fn attempt(&mut self, ready: &dyn Fn() -> Result<(), Never>) -> Exit<(), E>;

  fn wait(&mut self, delay: Duration) -> Result<Wait, E>;
}

fn before_attempt<E>(worker: &mut impl Worker<E>, delay: Duration) -> Result<(), Cause<E>> {
  let waited = match (worker.wait(delay), delay.is_zero().then_some(())) {
    (Ok(Wait::Elapsed), None) => worker.wait(Duration::ZERO),
    (result, _) => result,
  };

  match waited {
    Ok(Wait::Elapsed) => Ok(()),
    Ok(Wait::Interrupted) => Err(Cause::Interrupt),
    Err(fault) => Err(Cause::Fail(fault)),
  }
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
  pub fn run<E: Classified>(
    self,
    worker: &mut impl Worker<E>,
    elapsed: impl Fn() -> Result<Duration, Never>,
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
      match before_attempt(worker, delay) {
        Ok(()) => {}
        Err(cause) => {
          let Ok(reason) = StopReason::during_wait(&cause);
          break (Exit::Failure(cause), reason);
        }
      }

      let Ok(()) = supervision.begin();
      let ended = worker.attempt(&|| {
        let Ok(now) = elapsed();
        supervision.ready(now, &observe)
      });
      let Ok(next) = supervision.ended(&ended, &elapsed, &observe);

      match next {
        Next::Retry(gap) => delay = gap,
        Next::Stop(reason) => break (ended, reason),
      }
    };

    let Ok(()) = supervision.stopped(&exit, reason, &observe);
    exit
  }
}
