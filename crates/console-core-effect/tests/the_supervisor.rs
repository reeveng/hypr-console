#![cfg(feature = "host")]

use std::cell::Cell;
use std::time::Duration;

use console_core_effect::{
  Audience, Cause, Classification, Classified, Exit, Recovery, Schedule, StopReason, Supervisor,
  Wait, WorkerEvent,
};
use console_core_never::Never;

const FIRST: Duration = Duration::from_secs(1);
const STEADY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
  Disconnected,
  Unconfigured,
}

impl Classified for Fault {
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
  Fail(Fault),
  ConnectThenLose(Duration),
  Stop,
}

enum Interruption {
  DuringBackoff(Duration),
  BeforeAttempt(Duration),
}

#[derive(Debug, PartialEq, Eq)]
enum Observed {
  Retrying(Fault, Duration, u64),
  UnexpectedRetry,
  Recovered(u64, Duration, Duration),
  Stopped(StopReason, u64),
}

fn run(
  max_restarts: u32,
  attempts: &[Attempt],
  interruption: Option<Interruption>,
) -> Result<(Exit<(), Fault>, Vec<Observed>), Never> {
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

        Exit::Failure(Cause::Fail(Fault::Disconnected))
      }
      Some(Attempt::Stop) => Exit::Failure(Cause::Interrupt),
      None => Exit::Success(()),
    },
    |_, gap| {
      let wakes = clock.get().saturating_add(gap);
      let interrupted = match interruption {
        Some(Interruption::DuringBackoff(at)) => at <= wakes,
        Some(Interruption::BeforeAttempt(at)) => gap.is_zero() && at <= wakes,
        None => false,
      };

      Ok(match interrupted.then_some(()) {
        Some(()) => Wait::Interrupted,
        None => {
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
    Attempt::Fail(Fault::Disconnected),
    Attempt::ConnectThenLose(STEADY),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(1, &attempts, None);

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(Fault::Disconnected, FIRST, 1),
      Observed::Recovered(1, FIRST, FIRST),
      Observed::Retrying(Fault::Disconnected, FIRST, 2),
      Observed::Stopped(StopReason::Interrupted, 2),
    ]
  );
}

#[test]
fn a_connection_that_keeps_falling_over_spends_its_budget() {
  let attempts = [
    Attempt::Fail(Fault::Disconnected),
    Attempt::ConnectThenLose(Duration::ZERO),
    Attempt::Fail(Fault::Disconnected),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(2, &attempts, None);

  assert!(matches!(
    ended,
    Exit::Failure(Cause::Fail(Fault::Disconnected))
  ));
  assert_eq!(
    events,
    [
      Observed::Retrying(Fault::Disconnected, FIRST, 1),
      Observed::Recovered(1, FIRST, FIRST),
      Observed::Retrying(Fault::Disconnected, FIRST.saturating_mul(2), 2),
      Observed::Stopped(StopReason::BudgetExhausted, 2),
    ]
  );
}

#[test]
fn a_fatal_error_ends_a_retry_sequence_with_its_original_cause() {
  let attempts = [
    Attempt::Fail(Fault::Disconnected),
    Attempt::Fail(Fault::Unconfigured),
    Attempt::Stop,
  ];
  let Ok((ended, events)) = run(3, &attempts, None);

  assert!(matches!(
    ended,
    Exit::Failure(Cause::Fail(Fault::Unconfigured))
  ));
  assert_eq!(
    events,
    [
      Observed::Retrying(Fault::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Fatal, 1),
    ]
  );
}

#[test]
fn interruption_during_backoff_does_not_launch_a_restart() {
  let attempts = [Attempt::Fail(Fault::Disconnected), Attempt::Stop];
  let Ok((ended, events)) = run(3, &attempts, Some(Interruption::DuringBackoff(FIRST)));

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(Fault::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Interrupted, 0),
    ]
  );
}

#[test]
fn a_stop_pending_when_backoff_ends_prevents_the_next_attempt() {
  let attempts = [Attempt::Fail(Fault::Disconnected), Attempt::Stop];
  let Ok((ended, events)) = run(3, &attempts, Some(Interruption::BeforeAttempt(FIRST)));

  assert!(matches!(ended, Exit::Failure(Cause::Interrupt)));
  assert_eq!(
    events,
    [
      Observed::Retrying(Fault::Disconnected, FIRST, 1),
      Observed::Stopped(StopReason::Interrupted, 0),
    ]
  );
}

#[cfg(unix)]
#[test]
#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "this subprocess test owns the CONSOLE_TEST_STUCK_EFFECT_WORKER fixture selector"
  )
)]
fn shutdown_deadline_aborts_a_process_with_an_uncooperative_worker() -> std::io::Result<()> {
  use console_waiting::{clock::LiveClock, until_some_handed_result};
  use std::os::unix::process::ExitStatusExt;
  use std::process::Command;
  use std::sync::mpsc::{Receiver, sync_channel};

  use console_core_effect::Scope;

  const CHILD: &str = "CONSOLE_TEST_STUCK_EFFECT_WORKER";
  const CASE: &str = "shutdown_deadline_aborts_a_process_with_an_uncooperative_worker";
  const SIGABRT: i32 = 6;

  struct StuckCleanup(Receiver<()>);

  impl Drop for StuckCleanup {
    fn drop(&mut self) {
      let _timed_out = self.0.recv_timeout(Duration::from_secs(30));
    }
  }

  thread_local! {
    static CLEANUP: Cell<Option<StuckCleanup>> = const { Cell::new(None) };
  }

  match std::env::var(CHILD).as_deref() {
    Ok(mode) => {
      let (keep_alive, ignored) = sync_channel::<()>(1);
      let (tell, running) = sync_channel(1);
      let Ok(mut scope) = Scope::with_shutdown_budget(Duration::from_millis(50));
      let in_cleanup = mode == "cleanup";
      console_program_lifetime::threads::LocalThreads::run(scope.fork_scoped(
        (),
        (),
        move || {
          let _sent = tell.try_send(());
          let blocked = StuckCleanup(ignored);

          match in_cleanup.then_some(()) {
            Some(()) => CLEANUP.with(|slot| {
              slot.set(Some(blocked));
            }),
            None => drop(blocked),
          }

          Exit::<(), Never>::Success(())
        },
      ))?;
      running
        .recv_timeout(Duration::from_secs(2))
        .map_err(std::io::Error::other)?;
      drop(scope);
      drop(keep_alive);

      Err(std::io::Error::other(
        "shutdown returned with a running worker",
      ))
    }
    Err(&std::env::VarError::NotPresent) => {
      let executable = std::env::current_exe()?;
      let Ok(patience) =
        Schedule::asking_every(Duration::from_secs(5), Duration::from_millis(10));

      for mode in ["worker", "cleanup"] {
        let mut child = Command::new(&executable)
          .args(["--exact", CASE, "--quiet"])
          .env(CHILD, mode)
          .spawn()?;
        let Ok(mut clock) = LiveClock::started();
        let status = console_waiting::Effect::run(
          until_some_handed_result(patience, &mut child, |process| process.try_wait()),
          &mut clock,
        )?;

        match status {
          Some(exited) => assert_eq!(exited.signal(), Some(SIGABRT), "{mode}"),
          None => {
            child.kill()?;
            let _reaped = console_core_processes::commands::wait_child(
              &mut child,
              std::time::Duration::from_secs(10),
            )?;

            return Err(std::io::Error::other(
              "the hung worker outlived the shutdown deadline",
            ));
          }
        }
      }

      Ok(())
    }
    Err(fault @ std::env::VarError::NotUnicode(_)) => Err(std::io::Error::other(fault.clone())),
  }
}
