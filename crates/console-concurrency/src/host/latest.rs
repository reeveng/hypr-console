//! A worker that reads the latest state when woken. One queued wake is enough
//! while it waits or works, and shutdown drains the final wake before joining.
//! [`LatestValue`] carries the pending value itself and replaces it if a newer
//! value arrives while the worker is busy.

use std::sync::mpsc::{TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use console_core_never::Never;
use console_core_parallel_execution::{Failed, Worker, Workers};
use console_core_synchronization::nonpoison::{try_guard, unpoison};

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

#[doc = "One producer and one consumer share a single pending value. Neither endpoint waits for the other to process work."]
pub struct LatestSender<T>(Pending<T>);

pub struct LatestReceiver<T>(Pending<T>);

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the sole sender and its joined worker share one replaceable pending value"
  )
)]
struct Pending<T>(Arc<Mutex<Option<T>>>);

pub struct LatestValue<T> {
  pending: LatestSender<T>,
  worker: Latest,
}

impl<T> LatestSender<T> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "only the producer and consumer own this slot and neither endpoint can be cloned"
    )
  )]
  pub fn pair() -> Result<(Self, LatestReceiver<T>), Never> {
    let slot = Arc::new(Mutex::new(None));
    let input = Arc::clone(&slot);
    Ok((Self(Pending(slot)), LatestReceiver(Pending(input))))
  }

  #[doc = "Publish before signalling the consumer. Discard the previous value outside the lock."]
  pub fn replace(&self, value: T) -> Result<(), Never> {
    let previous = {
      let Ok(mut held) = self.0.lock();
      held.replace(value)
    };
    drop(previous);
    Ok(())
  }
}

impl<T> LatestReceiver<T> {
  #[doc = "Read without consuming. An empty slot or a writer holding it returns None immediately."]
  pub fn try_current(&self) -> Result<Option<T>, Never>
  where
    T: Copy,
  {
    let Pending(slot) = &self.0;
    Ok(try_guard(slot.try_lock()).and_then(|held| *held))
  }

  pub fn take(&mut self) -> Result<Option<T>, Never> {
    let Ok(mut held) = self.0.lock();
    Ok(held.take())
  }
}

impl<T> Pending<T> {
  fn lock(&self) -> Result<MutexGuard<'_, Option<T>>, Never> {
    lock_pending(&self.0)
  }
}

impl<T: Send + 'static> LatestValue<T> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: Workers>(
    name: String,
    work: impl FnMut(T) -> Result<(), Never> + Send + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |workers: &mut Dependency| Self::start_with(name, work, workers)
  }

  fn start_with<Dependency: Workers>(
    name: String,
    mut work: impl FnMut(T) -> Result<(), Never> + Send + 'static,
    workers: &mut Dependency,
  ) -> Result<Self, Dependency::StartError> {
    let Ok((pending, mut input)) = LatestSender::pair();
    let worker = Latest::start(name, move || {
      let Ok(next) = input.take();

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
      let Ok(mut pending) = self.pending.0.lock();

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
      let Ok(mut pending) = self.pending.0.lock();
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
  Ok(unpoison(pending.lock()))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use console_core_time::Duration;
  use std::io;

  #[test]
  fn snapshots_do_not_consume_or_wait_for_a_writer() {
    let Ok((sender, mut receiver)) = LatestSender::pair();
    assert_eq!(receiver.try_current(), Ok(None));
    let Ok(()) = sender.replace(42_u32);

    {
      let Ok(_writer) = sender.0.lock();
      assert_eq!(receiver.try_current(), Ok(None));
    }

    assert_eq!(receiver.try_current(), Ok(Some(42)));
    assert_eq!(receiver.take(), Ok(Some(42)));
    assert_eq!(receiver.try_current(), Ok(None));
  }

  #[test]
  fn clearing_a_snapshot_replaces_a_queued_save() {
    let Ok((pending, mut updates)) = LatestSender::pair();
    let Ok(()) = pending.replace(Some("draft"));
    let Ok(()) = pending.replace(None);
    assert_eq!(updates.take(), Ok(Some(None)));
    assert_eq!(updates.take(), Ok(None));
  }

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

  fn busy_worker(
    offer: std::sync::mpsc::SyncSender<u32>,
    resume: std::sync::mpsc::Receiver<()>,
    deadline: Duration,
  ) -> io::Result<LatestValue<u32>> {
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
    worker
      .submit(1)
      .map_err(|WorkerStopped| io::Error::other("worker stopped before first job"))?;
    Ok(worker)
  }

  #[test]
  fn a_busy_worker_gets_only_the_newest_pending_value_before_close()
  -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Duration::from_secs(2);
    let (offer, received) = sync_channel(3);
    let (release, resume) = sync_channel(1);
    let mut worker = busy_worker(offer, resume, deadline)?;

    let running = received.recv_timeout(deadline)?;
    assert_eq!(running, 1);
    assert_eq!(worker.submit(2), Ok(()));
    assert_eq!(worker.submit(3), Ok(()));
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
