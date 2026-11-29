//! A worker that reads the latest state when woken. One queued wake is enough
//! while it waits or works, and shutdown drains the final wake before joining.
//! [`LatestValue`] carries the pending value itself and replaces it if a newer
//! value arrives while the worker is busy.

use std::io;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use console_core_never::Never;
use console_core_parallel_execution::{Failed, Worker, Workers};

use crate::HostWorkers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerStopped;

pub struct Latest {
  wake: SyncSender<()>,
  worker: Worker,
}

impl Latest {
  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "the owner closes this receiver by dropping its sole sender before joining the worker"
    )
  )]
  pub fn start(
    name: String,
    mut work: impl FnMut() -> Result<(), Never> + Send + 'static,
  ) -> io::Result<Self> {
    let (wake, notices) = sync_channel(1);
    let worker = HostWorkers.start(name, move || {
      for () in notices {
        let Ok(()) = work();
      }
    })?;

    Ok(Self { wake, worker })
  }

  pub fn schedule(&self) -> Result<(), WorkerStopped> {
    match self.wake.try_send(()) {
      Ok(()) | Err(TrySendError::Full(())) => Ok(()),
      Err(TrySendError::Disconnected(())) => Err(WorkerStopped),
    }
  }

  pub fn close(self) -> Result<(), Failed> {
    drop(self.wake);

    self.worker.join()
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
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the sole sender and its joined worker share one replaceable pending value"
    )
  )]
  pub fn start(
    name: String,
    mut work: impl FnMut(T) -> Result<(), Never> + Send + 'static,
  ) -> io::Result<Self> {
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
    })?;

    Ok(Self { pending, worker })
  }

  pub fn submit(&mut self, value: T) -> Result<(), WorkerStopped> {
    let replaced = {
      let Ok(mut pending) = lock_pending(&self.pending);
      pending.replace(value)
    };
    drop(replaced);

    self.worker.schedule()
  }

  pub fn close(self) -> Result<(), Failed> {
    self.worker.close()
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
  use std::time::Duration;

  #[test]
  fn a_busy_worker_gets_only_the_newest_pending_value_before_close()
  -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Duration::from_secs(2);
    let (offer, received) = sync_channel(3);
    let (release, resume) = sync_channel(1);
    let mut worker = LatestValue::start("latest-value-test".to_owned(), move |value| {
      let _test_may_have_ended = offer.try_send(value);

      match (value == 1).then_some(()) {
        Some(()) => {
          let _test_may_have_ended = resume.recv_timeout(deadline);
        }
        None => {}
      }

      Ok(())
    })?;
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
}
