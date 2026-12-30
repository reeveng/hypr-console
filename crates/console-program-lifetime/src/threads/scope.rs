//! Cooperative worker scopes and the exits of work and resource cleanup.

use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::fmt;
use std::io;
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use console_core_never::Never;
use console_waiting::clock::SystemMonotonicClock;

use super::{LocalThreads, ThreadService, spawn};
use crate::{Cause, Defect, Effect, Exit};

#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord, Hash)]
pub enum FiberInstance {}

pub type FiberId = console_concurrency::Uuid<FiberInstance>;

pub type WorkerExits<Name, Value, Failure> = Vec<(Name, Exit<Value, Failure>)>;

#[doc = "Value worker with a cooperative stop signal and an owned join handle."]
pub struct Fiber<Stop, Value, Failure: fmt::Display> {
  id: FiberId,
  phase: Phase<Stop, Value, Failure>,
}

enum Phase<Stop, Value, Failure> {
  Running(Stop, JoinHandle<Exit<Value, Failure>>),
  Stopping(JoinHandle<Exit<Value, Failure>>),
  Joined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeStatus {
  Running,
  Finished,
}

impl From<bool> for ScopeStatus {
  fn from(finished: bool) -> Self {
    match finished {
      true => Self::Finished,
      false => Self::Running,
    }
  }
}

impl<Stop, Value: Send + 'static, Failure: fmt::Display + Send + 'static>
  Fiber<Stop, Value, Failure>
{
  #[doc = "Start a worker whose sole owner is the returned fiber."]
  #[doc = ""]
  #[doc = "Dropping the stop signal must be a nonblocking operation.'\""]
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: ThreadService>(
    stop: Stop,
    run: impl FnOnce() -> Exit<Value, Failure> + Send + 'static,
  ) -> impl Effect<Self, io::Error, Dependency> {
    move |threads: &mut Dependency| {
      let id = threads.fiber_id()?;
      let worker = spawn(thread::Builder::new(), run).run(threads)?;

      Ok(Self {
        id,
        phase: Phase::Running(stop, worker),
      })
    }
  }
}

impl<Stop, Value, Failure: fmt::Display> Fiber<Stop, Value, Failure> {
  pub fn id(&self) -> Result<FiberId, Never> {
    Ok(self.id)
  }

  pub fn status(&self) -> Result<ScopeStatus, Never> {
    let finished = match &self.phase {
      Phase::Running(_, worker) | Phase::Stopping(worker) => worker.is_finished(),
      Phase::Joined => true,
    };

    Ok(ScopeStatus::from(finished))
  }

  #[doc = "Deliver the stop signal, leaving the worker's exit available to join."]
  pub fn request_interrupt(&mut self) -> Result<(), Never> {
    match std::mem::replace(&mut self.phase, Phase::Joined) {
      Phase::Running(stop, worker) => {
        self.phase = Phase::Stopping(worker);
        drop(stop);
      }
      phase @ (Phase::Stopping(_) | Phase::Joined) => self.phase = phase,
    }

    Ok(())
  }

  #[doc = "Await a worker that is already finishing. The wait uses the default shutdown budget."]
  #[must_use]
  pub fn join(mut self) -> Exit<Value, Failure> {
    let Ok(_shutdown) = Shutdown::start(DEFAULT_SHUTDOWN);

    self.join_exit()
  }

  #[must_use]
  fn join_exit(&mut self) -> Exit<Value, Failure> {
    let Ok(ended) = self.join_worker();

    match ended {
      Some(exit) => exit,
      None => Exit::Failure(Cause::Die(Defect::ClosedScope)),
    }
  }

  #[must_use]
  pub fn interrupt(mut self) -> Exit<Value, Failure> {
    let Ok(_shutdown) = Shutdown::start(DEFAULT_SHUTDOWN);
    let Ok(()) = self.request_interrupt();

    self.join_exit()
  }

  fn join_worker(&mut self) -> Result<Option<Exit<Value, Failure>>, Never> {
    let (signal, worker) = match std::mem::replace(&mut self.phase, Phase::Joined) {
      Phase::Running(stop, worker) => (Some(stop), worker),
      Phase::Stopping(worker) => (None, worker),
      Phase::Joined => return Ok(None),
    };
    #[cfg_attr(
      dylint_lib = "explicit057_no_unbounded_wait",
      expect(
        explicit057_no_unbounded_wait,
        reason = "a separate shutdown watchdog aborts the process if the join or thread-local cleanup hangs"
      )
    )]
    let ended = worker.join();
    drop(signal);

    Ok(Some(match ended {
      Ok(exit) => exit,
      Err(panic) => Exit::Failure(Cause::Die(Defect::Panic(panic))),
    }))
  }
}

impl<Stop, Value, Failure: fmt::Display> Drop for Fiber<Stop, Value, Failure> {
  fn drop(&mut self) {
    match &self.phase {
      Phase::Joined => return,
      Phase::Running(..) | Phase::Stopping(_) => {}
    }

    let Ok(shutdown) = Shutdown::start(DEFAULT_SHUTDOWN);
    let Ok(()) = self.request_interrupt();
    let Ok(ended) = console_core_state_machine::portable::run_on_drop(
      Self::join_worker,
      self,
      "a dropped fiber must reap its worker after signalling it, with the shutdown watchdog bounding the join",
    );
    drop(shutdown);
    let Ok(()) = report(ended);
  }
}

const DEFAULT_SHUTDOWN: Duration = Duration::from_secs(3);

#[doc = "Join a scoped worker after its owner has signaled it to stop."]
pub fn join_scoped<Value>(worker: thread::ScopedJoinHandle<'_, Value>) -> Result<Value, Defect> {
  join_scoped_within(worker, Duration::ZERO).map_err(Defect::Panic)
}

#[doc = "Join a worker with a finite work budget, preserving its original panic payload."]
#[doc = "The watchdog aborts the process if work and thread teardown exceed the remaining budget plus the standard shutdown allowance."]
pub fn join_scoped_within<Value>(
  worker: thread::ScopedJoinHandle<'_, Value>,
  remaining: Duration,
) -> thread::Result<Value> {
  let Ok(_shutdown) = Shutdown::start(remaining.within_limits_add(DEFAULT_SHUTDOWN));

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the shutdown watchdog bounds the join and thread-local teardown"
    )
  )]
  {
    worker.join()
  }
}

#[doc = "Leave the join in the owning thread so the watchdog can also bound native"]
#[doc = "thread teardown, including thread-local destructors."]
struct Shutdown {
  _cancel: SyncSender<()>,
}

impl Shutdown {
  #[must_use]
  fn start(budget: Duration) -> Result<Self, Never> {
    let Ok(started) = SystemMonotonicClock::observe();
    let (cancel, waiting) = sync_channel(1);
    let spawned = LocalThreads::run(spawn(
      thread::Builder::new().name(String::from("effect-shutdown")),
      move || {
        let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
        let remaining = budget.within_limits_subtract(elapsed);

        match waiting.recv_timeout(remaining) {
          Ok(()) | Err(RecvTimeoutError::Disconnected) => drop(waiting),
          Err(RecvTimeoutError::Timeout) => abort_shutdown(),
        }
      },
    ));

    match spawned {
      Ok(watchdog) => {
        let Ok(()) = super::let_go(watchdog);
        Ok(Self { _cancel: cancel })
      }
      Err(_cannot_guard_shutdown) => abort_shutdown(),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit042_no_leaving_early",
  expect(
    explicit042_no_leaving_early,
    reason = "a stuck worker prevents process cleanup, so terminate for supervised recovery"
  )
)]
fn abort_shutdown() -> ! {
  std::process::abort()
}

#[doc = "Value group of workers with a single shutdown budget."]
#[doc = ""]
#[doc = "The scope signals every child before waiting. Value worker still running at the"]
#[doc = "deadline aborts the process so a service supervisor can restart it."]
pub struct Scope<Stop, Value, Failure: fmt::Display, Name = ()> {
  children: Vec<(Name, Fiber<Stop, Value, Failure>)>,
  shutdown: Duration,
}

impl<Stop, Value, Failure: fmt::Display, Name> Default for Scope<Stop, Value, Failure, Name> {
  fn default() -> Self {
    let Ok(scope) = Self::with_shutdown_budget(DEFAULT_SHUTDOWN);

    scope
  }
}

impl<Stop, Value: Send + 'static, Failure: fmt::Display + Send + 'static, Name>
  Scope<Stop, Value, Failure, Name>
{
  #[doc = "Start a worker and register its lifetime with this scope."]
  #[doc = ""]
  #[doc = "Dropping the stop signal must be a nonblocking operation."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn fork_scoped<Dependency: ThreadService>(
    &mut self,
    name: Name,
    stop: Stop,
    run: impl FnOnce() -> Exit<Value, Failure> + Send + 'static,
  ) -> impl Effect<(), io::Error, Dependency> {
    move |threads: &mut Dependency| {
      let worker = Fiber::start(stop, run).run(threads)?;
      self.children.push((name, worker));

      Ok(())
    }
  }
}

impl<Stop, Value, Failure: fmt::Display, Name> Scope<Stop, Value, Failure, Name> {
  pub fn with_shutdown_budget(shutdown: Duration) -> Result<Self, Never> {
    Ok(Self {
      children: Vec::new(),
      shutdown,
    })
  }

  #[doc = "Return each child's exit in registration order, including cleanup failures."]
  pub fn close(mut self) -> Result<WorkerExits<Name, Value, Failure>, Never> {
    self.stop_all()
  }

  fn stop_all(&mut self) -> Result<WorkerExits<Name, Value, Failure>, Never> {
    let _shutdown = (!self.children.is_empty()).then(|| {
      let Ok(watchdog) = Shutdown::start(self.shutdown);

      watchdog
    });

    for (_, fiber) in &mut self.children {
      let Ok(()) = fiber.request_interrupt();
    }

    Ok(
      self
        .children
        .drain(..)
        .map(|(name, mut fiber)| (name, fiber.join_exit()))
        .collect(),
    )
  }
}

impl<Stop, Value, Failure: fmt::Display, Name> Drop for Scope<Stop, Value, Failure, Name> {
  fn drop(&mut self) {
    let Ok(exits) = self.stop_all();

    for (_, exit) in exits {
      let Ok(()) = report(Some(exit));
    }
  }
}

fn report<Value, Failure: fmt::Display>(
  ended: Option<Exit<Value, Failure>>,
) -> Result<(), Never> {
  match ended {
    Some(Exit::Failure(Cause::Interrupt) | Exit::Success(_)) | None => {}
    Some(Exit::Failure(cause)) => console_core_logging::warn!("scoped worker ended: {cause}"),
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use std::cell::Cell;
  use std::panic::resume_unwind;

  use super::*;
  use crate::acquire_release;

  #[derive(Debug)]
  enum ScopeError {
    Acquire,
    Work,
    Release,
  }

  #[test]
  fn closing_keeps_the_exit_of_a_worker_that_finishes() -> io::Result<()> {
    let scope = LocalThreads::run(Fiber::start((), || Exit::<_, Never>::Success(9)))?;

    assert!(matches!(scope.interrupt(), Exit::Success(9)));

    Ok(())
  }

  #[test]
  fn a_second_interrupt_preserves_the_worker_exit() -> io::Result<()> {
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};

    let (stop, receiver) = sync_channel::<()>(1);
    let mut fiber = LocalThreads::run(Fiber::start(stop, move || {
      let stopped = receiver.recv_timeout(Duration::from_secs(2));

      Exit::<_, Never>::Success(stopped)
    }))?;
    let Ok(()) = fiber.request_interrupt();
    let Ok(()) = fiber.request_interrupt();

    assert!(matches!(fiber.join(), Exit::Success(Err(RecvTimeoutError::Disconnected))));
    Ok(())
  }

  #[test]
  fn a_scope_signals_every_worker_before_joining_and_returns_all_exits() -> io::Result<()> {
    use console_core_time::Duration;
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};

    let budget = Duration::from_secs(2);
    let (stop_first, first_stopped) = sync_channel::<()>(1);
    let (stop_second, second_stopped) = sync_channel::<()>(1);
    let (finished, second_finished) = sync_channel(1);
    let mut scope = Scope::default();
    LocalThreads::run(scope.fork_scoped("first", stop_first, move || {
      assert_eq!(
        first_stopped.recv_timeout(budget),
        Err(RecvTimeoutError::Disconnected)
      );
      assert_eq!(second_finished.recv_timeout(budget), Ok(()));
      let Ok(resource) = acquire_release(
        |_: &mut ()| Ok(()),
        |(), _: &Exit<u32, io::Error>| Err(io::Error::other("release failed")),
      );

      resource.scoped(&mut (), |_, _| Exit::Failure(Cause::Interrupt))
    }))?;
    LocalThreads::run(scope.fork_scoped("second", stop_second, move || {
      assert_eq!(
        second_stopped.recv_timeout(budget),
        Err(RecvTimeoutError::Disconnected)
      );
      assert_eq!(finished.try_send(()), Ok(()));

      Exit::Success(2_u32)
    }))?;
    let Ok(exits) = scope.close();

    assert!(matches!(
      exits.as_slice(),
      [("first", Exit::Failure(Cause::Sequential(work, cleanup))), ("second", Exit::Success(2))]
        if matches!((work.as_ref(), cleanup.as_ref()), (Cause::Interrupt, Cause::Fail(fault))
          if fault.to_string() == "release failed")
    ));

    Ok(())
  }

  #[test]
  fn an_unwound_worker_reports_its_defect() -> io::Result<()> {
    let scope = LocalThreads::run(Fiber::start((), || -> Exit<(), Never> {
      resume_unwind(Box::new("worker failed"))
    }))?;
    let exit = scope.interrupt();
    assert!(matches!(
      exit,
      Exit::Failure(Cause::Die(Defect::Panic(payload)))
        if payload.downcast_ref::<&str>() == Some(&"worker failed")
    ));

    Ok(())
  }

  #[test]
  fn the_finalizer_sees_the_work_failure_and_both_failures_are_retained() {
    let releases = Cell::new(0_u32);
    let Ok(resource) = acquire_release(
      |_: &mut ()| Ok(()),
      |(), exit: &Exit<(), ScopeError>| {
        assert!(matches!(exit, Exit::Failure(Cause::Fail(ScopeError::Work))));
        releases.set(releases.get().within_limits_add(1));

        Err(ScopeError::Release)
      },
    );
    let exit = resource.scoped(&mut (), |(), ()| {
      Exit::Failure(Cause::Fail(ScopeError::Work))
    });

    assert_eq!(releases.get(), 1);
    assert!(matches!(
      exit,
      Exit::Failure(Cause::Sequential(work, cleanup))
        if matches!((work.as_ref(), cleanup.as_ref()), (Cause::Fail(ScopeError::Work), Cause::Fail(ScopeError::Release)))
    ));
  }

  #[test]
  fn an_acquired_resource_is_released_after_the_work_unwinds() {
    let releases = Cell::new(0_u32);
    let Ok(resource) = acquire_release(
      |_: &mut ()| Ok(()),
      |(), exit: &Exit<(), ScopeError>| {
        assert!(matches!(exit, Exit::Failure(Cause::Die(_))));
        releases.set(releases.get().within_limits_add(1));

        Ok(())
      },
    );
    let exit = resource.scoped(&mut (), |(), ()| resume_unwind(Box::new("work failed")));

    assert_eq!(releases.get(), 1);
    assert!(matches!(exit, Exit::Failure(Cause::Die(Defect::Panic(_)))));
  }

  #[test]
  fn an_interruption_and_a_panicking_finalizer_are_both_retained() {
    let releases = Cell::new(0_u32);
    let Ok(resource) = acquire_release(
      |_: &mut ()| Ok(()),
      |(), exit: &Exit<(), ScopeError>| -> Result<(), ScopeError> {
        assert!(matches!(exit, Exit::Failure(Cause::Interrupt)));
        releases.set(releases.get().within_limits_add(1));

        resume_unwind(Box::new("cleanup failed"))
      },
    );
    let exit = resource.scoped(&mut (), |(), ()| Exit::Failure(Cause::Interrupt));

    assert_eq!(releases.get(), 1);
    assert!(matches!(
      exit,
      Exit::Failure(Cause::Sequential(work, cleanup))
        if matches!((work.as_ref(), cleanup.as_ref()), (Cause::Interrupt, Cause::Die(Defect::Panic(_))))
    ));
  }

  #[test]
  fn a_failed_acquisition_has_no_finalizer_to_run() {
    let releases = Cell::new(0_u32);
    let Ok(resource) = acquire_release(
      |_: &mut ()| Err(ScopeError::Acquire),
      |(), _exit: &Exit<(), ScopeError>| {
        releases.set(releases.get().within_limits_add(1));

        Ok(())
      },
    );
    let exit = resource.scoped(&mut (), |(), ()| Exit::Success(()));

    assert_eq!(releases.get(), 0);
    assert!(matches!(
      exit,
      Exit::Failure(Cause::Fail(ScopeError::Acquire))
    ));
  }
}
