//! A shutdown deadline aborts a Unix process with a worker that cannot finish.

#![cfg(unix)]

use std::cell::Cell;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::sync::mpsc::{Receiver, sync_channel};

use console_core_internal_programs::{LocalInternalPrograms, current_command};
use console_core_never::Never;
use console_core_processes::Effect;
use console_core_processes::commands::command_status;
use console_core_time::Duration;
use console_program_lifetime::threads::{Exit, LocalThreads, Scope};
use rustix::process::Signal;

const WORKER: &str = "fixture_stuck_worker";
const CLEANUP: &str = "fixture_stuck_cleanup";
const CHILD: &str = "console-effect-shutdown-child";

struct StuckCleanup(Receiver<()>);

impl Drop for StuckCleanup {
  fn drop(&mut self) {
    #[cfg_attr(
      dylint_lib = "explicit112_blocking_scope",
      expect(
        explicit112_blocking_scope,
        reason = "this subprocess deliberately stalls in cleanup to exercise the shutdown watchdog"
      )
    )]
    let _timed_out = self.0.recv_timeout(Duration::from_secs(30));
  }
}

enum Stall {
  Worker,
  Cleanup,
}

enum Invocation {
  Child,
  TestRunner,
}

impl From<bool> for Invocation {
  fn from(marked: bool) -> Self {
    match marked {
      true => Self::Child,
      false => Self::TestRunner,
    }
  }
}

thread_local! {
  static LATE_CLEANUP: Cell<Option<StuckCleanup>> = const { Cell::new(None) };
}

#[test]
fn shutdown_deadline_aborts_a_process_with_an_uncooperative_worker() -> io::Result<()> {
  for case in [WORKER, CLEANUP] {
    let mut process = LocalInternalPrograms::run(current_command())?;
    process.args(["--ignored", "--exact", case, "--quiet", "--skip", CHILD]);
    let exited = Effect::run(command_status(Duration::from_secs(5)), &mut process)?;

    assert_eq!(exited.signal(), Some(Signal::ABORT.as_raw()), "{case}");
  }

  Ok(())
}

#[test]
#[ignore = "started by the shutdown deadline test in a child process"]
fn fixture_stuck_worker() -> io::Result<()> {
  run_fixture(Stall::Worker)
}

#[test]
#[ignore = "started by the shutdown deadline test in a child process"]
fn fixture_stuck_cleanup() -> io::Result<()> {
  run_fixture(Stall::Cleanup)
}

fn run_fixture(stalled: Stall) -> io::Result<()> {
  let invocation = Invocation::from(std::env::args_os().any(|argument| argument == CHILD));

  match invocation {
    Invocation::Child => {}
    Invocation::TestRunner => return Ok(()),
  }

  let (keep_alive, ignored) = sync_channel::<()>(1);
  let (tell, running) = sync_channel(1);
  let Ok(mut scope) = Scope::with_shutdown_budget(Duration::from_millis(50));

  LocalThreads::run(scope.fork_scoped((), (), move || {
    let _sent = tell.try_send(());
    let blocked = StuckCleanup(ignored);

    match stalled {
      Stall::Cleanup => LATE_CLEANUP.with(|slot| {
        slot.set(Some(blocked));
      }),
      Stall::Worker => drop(blocked),
    }

    Exit::<(), Never>::Success(())
  }))?;
  running
    .recv_timeout(Duration::from_secs(2))
    .map_err(io::Error::other)?;
  drop(scope);
  drop(keep_alive);

  Err(io::Error::other("shutdown returned with a running worker"))
}
