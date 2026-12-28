#![cfg(feature = "host")]

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::cell::Cell;

use console_core_effect::{
  Audience, Cause, Classification, Classified, Exit, Recovery, Schedule, StopReason, Supervisor,
  Wait, Worker, WorkerEvent,
};
use console_core_never::Never;

const FIRST: Duration = Duration::from_secs(1);
const STEADY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupervisorError {
  Disconnected,
  Unconfigured,
}

impl Classified for SupervisorError {
  fn classification(&self) -> Result<Classification, Never> {
    Ok(Classification {
      recovery: match self {
        Self::Disconnected => Recovery::Retryable,
        Self::Unconfigured => Recovery::Fatal,
      },
      audience: Audience::Internal,
    })
  }
}

enum Attempt {
  Fail(SupervisorError),
  ConnectThenLose(Duration),
  Stop,
}

enum Interruption {
  DuringBackoff(Duration),
  BeforeAttempt(Duration),
}

#[derive(Debug, PartialEq, Eq)]
enum Observed {
  Retrying(SupervisorError, Duration, u64),
  UnexpectedRetry,
  Recovered(u64, Duration, Duration),
  Stopped(StopReason, u64),
}

impl From<WorkerEvent<'_, SupervisorError>> for Observed {
  fn from(event: WorkerEvent<'_, SupervisorError>) -> Self {
    match event {
      WorkerEvent::Retrying {
        cause: Cause::Fail(fault),
        delay,
        next_restart,
      } => Self::Retrying(*fault, delay, next_restart),
      WorkerEvent::Retrying { .. } => Self::UnexpectedRetry,
      WorkerEvent::Recovered {
        restarts,
        at,
        outage,
      } => Self::Recovered(restarts, at, outage),
      WorkerEvent::Stopped {
        reason, restarts, ..
      } => Self::Stopped(reason, restarts),
    }
  }
}

struct Script<'a> {
  attempts: std::slice::Iter<'a, Attempt>,
  clock: &'a Cell<Duration>,
  interruption: Option<Interruption>,
}

impl Worker<SupervisorError> for Script<'_> {
  fn attempt(&mut self, ready: &dyn Fn() -> Result<(), Never>) -> Exit<(), SupervisorError> {
    match self.attempts.next() {
      Some(Attempt::Fail(fault)) => Exit::Failure(Cause::Fail(*fault)),
      Some(Attempt::ConnectThenLose(uptime)) => {
        let Ok(()) = ready();
        let Ok(()) = ready();
        self.clock.set(self.clock.get().within_limits_add(*uptime));

        Exit::Failure(Cause::Fail(SupervisorError::Disconnected))
      }
      Some(Attempt::Stop) => Exit::Failure(Cause::Interrupt),
      None => Exit::Success(()),
    }
  }

  fn wait(&mut self, gap: Duration) -> Result<Wait, SupervisorError> {
    let wakes = self.clock.get().within_limits_add(gap);
    let until_interrupt = match self.interruption {
      Some(Interruption::DuringBackoff(at)) => Some(at),
      Some(Interruption::BeforeAttempt(at)) => gap.is_zero().then_some(at),
      None => None,
    };
    let reached = until_interrupt.map(|at| at.cmp(&wakes));

    Ok(match reached {
      Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => Wait::Interrupted,
      Some(std::cmp::Ordering::Greater) | None => {
        self.clock.set(wakes);
        Wait::Elapsed
      }
    })
  }
}

fn run(
  max_restarts: u32,
  attempts: &[Attempt],
  interruption: Option<Interruption>,
) -> Result<(Exit<(), SupervisorError>, Vec<Observed>), Never> {
  let Ok(schedule) = Schedule::exponential(FIRST, Duration::from_secs(4));
  let supervisor = Supervisor {
    schedule,
    max_restarts,
    steady_after: STEADY,
  };
  let clock = Cell::new(Duration::ZERO);
  let events = Cell::new(Vec::new());
  let mut script = Script {
    attempts: attempts.iter(),
    clock: &clock,
    interruption,
  };
  let ended = supervisor.run(
    &mut script,
    || Ok(clock.get()),
    |event| {
      let mut recorded = events.take();
      recorded.push(Observed::from(event));
      events.set(recorded);

      Ok(())
    },
  );

  Ok((ended, events.into_inner()))
}

#[test]
fn a_steady_recovery_replenishes_the_budget_and_resets_the_delay() {
  let attempts = [
    Attempt::Fail(SupervisorError::Disconnected),
    Attempt::ConnectThenLose(STEADY),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(1, &attempts, None);

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 1),
      Observed::Recovered(1, FIRST, FIRST),
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 2),
      Observed::Stopped(StopReason::Interrupted, 2),
    ]
  );
}

#[test]
fn a_connection_that_keeps_falling_over_spends_its_budget() {
  let attempts = [
    Attempt::Fail(SupervisorError::Disconnected),
    Attempt::ConnectThenLose(Duration::ZERO),
    Attempt::Fail(SupervisorError::Disconnected),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(2, &attempts, None);

  assert!(matches!(
    ended,
    Exit::Failure(Cause::Fail(SupervisorError::Disconnected))
  ));
  assert_eq!(
    events,
    [
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 1),
      Observed::Recovered(1, FIRST, FIRST),
      Observed::Retrying(
        SupervisorError::Disconnected,
        FIRST.within_limits_multiply(2),
        2
      ),
      Observed::Stopped(StopReason::BudgetExhausted, 2),
    ]
  );
}

#[test]
fn a_fatal_error_ends_a_retry_sequence_with_its_original_cause() {
  let attempts = [
    Attempt::Fail(SupervisorError::Disconnected),
    Attempt::Fail(SupervisorError::Unconfigured),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(3, &attempts, None);

  assert!(matches!(
    ended,
    Exit::Failure(Cause::Fail(SupervisorError::Unconfigured))
  ));
  assert_eq!(
    events,
    [
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Fatal, 1),
    ]
  );
}

#[test]
fn interruption_during_backoff_does_not_launch_a_restart() {
  let attempts = [Attempt::Fail(SupervisorError::Disconnected), Attempt::Stop];
  let Ok((ended, events)) = run(3, &attempts, Some(Interruption::DuringBackoff(FIRST)));

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Interrupted, 0),
    ]
  );
}

#[test]
fn a_stop_pending_when_backoff_ends_prevents_the_next_attempt() {
  let attempts = [Attempt::Fail(SupervisorError::Disconnected), Attempt::Stop];
  let Ok((ended, events)) = run(3, &attempts, Some(Interruption::BeforeAttempt(FIRST)));

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(SupervisorError::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Interrupted, 0),
    ]
  );
}
