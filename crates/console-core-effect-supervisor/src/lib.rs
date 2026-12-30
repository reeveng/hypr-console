//! Runs one worker attempt at a time and observes its recovery and termination.

#![cfg_attr(not(feature = "host"), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "host")]
mod supervision;

use console_core_time::Duration;

use console_core_never::Never;

use console_core_effect_reconnect::Wait;
use console_core_failures::{Classified, Recovery};
use console_core_iteration::{Endless, Step, iterate};
use console_core_schedules::Schedule;
use console_program_lifetime::{Cause, Defect, Exit};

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
  match delay.as_nanos() {
    0 => {}
    1.. => wait(worker, delay)?,
  }

  wait(worker, Duration::ZERO)
}

fn wait<E>(worker: &mut impl Worker<E>, delay: Duration) -> Result<(), Cause<E>> {
  match worker.wait(delay) {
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
    let start = (worker, &mut supervision, Duration::ZERO);
    let stopped = iterate(start, |(current, state, delay)| {
      match before_attempt(current, delay) {
        Ok(()) => {}
        Err(cause) => {
          let Ok(reason) = StopReason::during_wait(&cause);
          return Ok(Step::Halt((Exit::Failure(cause), reason)));
        }
      }

      let Ok(()) = state.begin();
      let ended = current.attempt(&|| {
        let Ok(now) = elapsed();
        state.ready(now, &observe)
      });
      let Ok(next) = state.ended(&ended, &elapsed, &observe);

      Ok(match next {
        Next::Retry(gap) => Step::Again((current, state, gap)),
        Next::Stop(reason) => Step::Halt((ended, reason)),
      })
    });
    supervision.finish(stopped, &observe)
  }
}

impl Supervision {
  #[must_use]
  fn finish<E>(
    self,
    stopped: Result<(Exit<(), E>, StopReason), Endless>,
    observe: &impl Fn(WorkerEvent<'_, E>) -> Result<(), Never>,
  ) -> Exit<(), E> {
    let (exit, reason) = match stopped {
      Ok(outcome) => outcome,
      Err(error) => (
        Exit::Failure(Cause::Die(Defect::Iteration(error))),
        StopReason::Fatal,
      ),
    };

    let Ok(()) = self.stopped(&exit, reason, observe);
    exit
  }
}
