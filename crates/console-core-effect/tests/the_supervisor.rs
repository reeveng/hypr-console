#![cfg(feature = "host")]

use console_core_time::Duration;
use std::cell::Cell;

use console_core_effect::{
  Audience, Cause, Classification, Classified, Exit, Recovery, Schedule, StopReason, Supervisor,
  Wait, WorkerEvent,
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
  let ended = supervisor.run(
    &mut attempts.iter(),
    || Ok(clock.get()),
    |script, ready| match script.next() {
      Some(Attempt::Fail(fault)) => Exit::Failure(Cause::Fail(*fault)),
      Some(Attempt::ConnectThenLose(uptime)) => {
        let Ok(()) = ready();
        let Ok(()) = ready();
        clock.set(clock.get().saturating_add(*uptime));

        Exit::Failure(Cause::Fail(SupervisorError::Disconnected))
      }
      Some(Attempt::Stop) => Exit::Failure(Cause::Interrupt),
      None => Exit::Success(()),
    },
    |_, gap| {
      let wakes = clock.get().saturating_add(gap);
      let until_interrupt = match interruption {
        Some(Interruption::DuringBackoff(at)) => Some(at),
        Some(Interruption::BeforeAttempt(at)) => gap.is_zero().then_some(at),
        None => None,
      };
      let reached = until_interrupt.map(|at| at.cmp(&wakes));

      Ok(match reached {
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => Wait::Interrupted,
        Some(std::cmp::Ordering::Greater) | None => {
          clock.set(wakes);

          Wait::Elapsed
        }
      })
    },
    |event| {
      let observed = match event {
        WorkerEvent::Retrying {
          cause: Cause::Fail(fault),
          delay,
          next_restart,
        } => Observed::Retrying(*fault, delay, next_restart),
        WorkerEvent::Retrying { .. } => Observed::UnexpectedRetry,
        WorkerEvent::Recovered {
          restarts,
          at,
          outage,
        } => Observed::Recovered(restarts, at, outage),
        WorkerEvent::Stopped {
          reason, restarts, ..
        } => Observed::Stopped(reason, restarts),
      };
      let mut recorded = events.take();
      recorded.push(observed);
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
      Observed::Retrying(SupervisorError::Disconnected, FIRST.saturating_mul(2), 2),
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
