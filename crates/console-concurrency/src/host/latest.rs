//! A worker that reads the latest state when woken. One queued wake is enough
//! while it waits or works, and shutdown drains the final wake before joining.
//! [`LatestValue`] carries the pending value itself and replaces it if a newer
//! value arrives while the worker is busy.

use std::sync::mpsc::{TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use console_core_never::Never;
use console_core_parallel_execution::{Failed, Worker, Workers};

use super::lifecycle::{Lifecycle, Running};
use crate::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerStopped;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsubmitted<T>(pub T);

pub struct Latest {
  lifecycle: Lifecycle<(), [Worker; 1]>,
}

impl Latest {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: Workers>(
    name: String,
    work: impl FnMut() -> Result<(), Never> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| Self::start_with(name, work, workers)
  }

  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the owner closes this receiver by dropping its sole sender before joining the worker"
    )
  )]
  fn start_with<Dependency: Workers>(
    name: String,
    mut work: impl FnMut() -> Result<(), Never> + Send + 'static,
    workers: &Dependency,
  ) -> Result<Self, Dependency::StartError> {
    let (wake, notices) = sync_channel(1);
    let worker = workers.start(name, move || {
      for () in notices {
        let Ok(()) = work();
      }
    })?;

    Ok(Self {
      lifecycle: Lifecycle::Running(Running {
        input: wake,
        workers: [worker],
      }),
    })
  }

  pub fn schedule(&self) -> Result<(), WorkerStopped> {
    match self.lifecycle.submit(()) {
      Ok(()) | Err(TrySendError::Full(())) => Ok(()),
      Err(TrySendError::Disconnected(())) => Err(WorkerStopped),
    }
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn drain<Executor: Workers>(mut self) -> impl Effect<(), Failed, Executor> {
    move |host: &mut Executor| self.lifecycle.drain(host)
  }

  pub fn close(self) -> Result<(), Failed> {
    super::HostWorkers::run(self.drain())
  }
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the sole sender and its joined worker share one replaceable pending value"
  )
)]
pub struct LatestValue<T> {
  pending: Arc<Mutex<Option<T>>>,
  worker: Latest,
}

impl<T: Send + 'static> LatestValue<T> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: Workers>(
    name: String,
    work: impl FnMut(T) -> Result<(), Never> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| Self::start_with(name, work, workers)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the sole sender and its joined worker share one replaceable pending value"
    )
  )]
  fn start_with<Dependency: Workers>(
    name: String,
    mut work: impl FnMut(T) -> Result<(), Never> + Send + 'static,
    workers: &mut Dependency,
  ) -> Result<Self, Dependency::StartError> {
    let pending = Arc::new(Mutex::new(None));
    let input = Arc::clone(&pending);
    let worker = Latest::start(name, move || {
      let next = {
        let Ok(mut held) = lock_pending(&input);
        held.take()
      };

      match next {
        Some(value) => work(value),
        None => Ok(()),
      }
    })
    .run(workers)?;

    Ok(Self { pending, worker })
  }

  pub fn submit(&mut self, value: T) -> Result<(), WorkerStopped> {
    self
      .try_submit(value)
      .map_err(|Unsubmitted(_value)| WorkerStopped)
  }

  #[doc = "Queue the latest value, or return it if the worker has stopped."]
  pub fn try_submit(&mut self, value: T) -> Result<(), Unsubmitted<T>> {
    let replaced = {
      let Ok(mut pending) = lock_pending(&self.pending);

      match self.worker.schedule() {
        Ok(()) => pending.replace(value),
        Err(WorkerStopped) => return Err(Unsubmitted(value)),
      }
    };
    drop(replaced);

    Ok(())
  }

  #[doc = "Discard the queued value. Work the worker has already taken can still complete."]
  pub fn clear_pending(&mut self) -> Result<(), Never> {
    let removed = {
      let Ok(mut pending) = lock_pending(&self.pending);
      pending.take()
    };
    drop(removed);

    Ok(())
  }

  #[must_use = "this effect does nothing until it is run"]
  pub fn drain<Executor: Workers>(self) -> impl Effect<(), Failed, Executor> {
    self.worker.drain()
  }

  pub fn close(self) -> Result<(), Failed> {
    super::HostWorkers::run(self.drain())
  }
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  expect(
    explicit057_no_unbounded_wait,
    reason = "the two holders only take or replace one value before releasing the guard and running or dropping work"
  )
)]
fn lock_pending<T>(pending: &Mutex<Option<T>>) -> Result<MutexGuard<'_, Option<T>>, Never> {
  Ok(match pending.lock() {
    Ok(held) => held,
    Err(poisoned) => poisoned.into_inner(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use console_core_time::Duration;
  use std::io;

  #[test]
  fn a_closed_worker_returns_the_value_for_recovery() -> Result<(), Box<dyn std::error::Error>> {
    let mut worker = HostWorkers::run(LatestValue::start(
      "closed-value-test".to_owned(),
      |_: String| Ok(()),
    ))?;
    let (wake, notices) = sync_channel(1);
    drop(notices);

    match &mut worker.worker.lifecycle {
      Lifecycle::Running(active) => active.input = wake,
      Lifecycle::Closed => {
        return Err(Box::<dyn std::error::Error>::from("worker already stopped"));
      }
    }

    assert_eq!(
      worker.try_submit("recover this".to_owned()),
      Err(Unsubmitted("recover this".to_owned())),
    );
    assert_eq!(worker.close(), Ok(()));

    Ok(())
  }

  #[test]
  fn a_busy_worker_gets_only_the_newest_pending_value_before_close()
  -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Duration::from_secs(2);
    let (offer, received) = sync_channel(3);
    let (release, resume) = sync_channel(1);
    let mut worker = HostWorkers::run(LatestValue::start(
      "latest-value-test".to_owned(),
      move |value| {
        let _test_may_have_ended = offer.try_send(value);

        match value {
          1 => {
            let _test_may_have_ended = resume.recv_timeout(deadline);
          }
          _ => {}
        }

        Ok(())
      },
    ))?;
    let stopped = |_fault| io::Error::other("worker stopped while testing");

    worker.submit(1_u32).map_err(stopped)?;
    let running = received.recv_timeout(deadline)?;
    assert_eq!(running, 1);
    worker.submit(2).map_err(stopped)?;
    worker.submit(3).map_err(stopped)?;
    release.send(())?;
    worker
      .close()
      .map_err(|_defect| io::Error::other("worker failed while testing"))?;
    let pending = received.recv_timeout(deadline)?;
    assert_eq!(pending, 3);
    assert_eq!(
      received.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    );

    Ok(())
  }

  #[test]
  fn clearing_a_pending_job_leaves_the_running_job_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Duration::from_secs(2);
    let (begin, begun) = sync_channel(2);
    let (release, resume) = sync_channel::<()>(1);
    let mut worker = HostWorkers::run(LatestValue::start(
      "clear-pending-test".to_owned(),
      move |value| {
        let _test_may_have_ended = begin.try_send(value);
        let _test_may_have_ended = resume.recv_timeout(deadline);
        Ok(())
      },
    ))?;
    let stopped = |WorkerStopped| io::Error::other("worker stopped while testing");
    worker.submit(1_u32).map_err(stopped)?;
    let running = begun.recv_timeout(deadline)?;
    assert_eq!(running, 1);
    worker.submit(2).map_err(stopped)?;
    let Ok(()) = worker.clear_pending();
    drop(release);
    worker
      .close()
      .map_err(|_failed| io::Error::other("worker failed while testing"))?;
    assert_eq!(
      begun.try_recv(),
      Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
    Ok(())
  }
}
