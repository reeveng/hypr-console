//! Picture jobs own their inputs and can run after the decoder submits them.
//! Workers claim jobs in FIFO order so a later picture waiting on a reference
//! always has an older worker making progress. Both decoders allow two queued
//! pictures beyond their worker count. Once the sender is dropped, workers
//! finish queued jobs and exit.
//! An uncaught job panic aborts the process because dependents may already be
//! waiting for a result that the failed job can no longer publish.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, mpsc};

use super::inbox::Inbox;
use super::lifecycle::{Lifecycle, Running};

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::index;

use crate::{Effect, Failed, Worker, Workers};

type Task = Box<dyn FnOnce() + Send>;

const QUEUED_PICTURES: u32 = 2;

pub struct FifoPool {
  lifecycle: Lifecycle<Task, Vec<Worker>>,
}

impl FifoPool {
  /// The calling parser occupies one slot. Keep two additional queued pictures.
  pub fn with_workers(name: &str, host: &impl Workers) -> Result<(Option<Self>, u32), Never> {
    let Ok(limit) = host.parallelism();

    match limit.get() {
      0 | 1 => Ok((None, 1)),
      width => {
        let Ok(started) = Self::start(name, width.wrapping_sub(1), host);
        Ok(match started {
          Some(pool) => (Some(pool), width),
          None => (None, 1),
        })
      }
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "persistent workers must claim jobs from one FIFO receiver; the decoder owns its only sender and closing it ends every worker"
    )
  )]
  fn start(name: &str, width: u32, mut host: &impl Workers) -> Result<Option<Self>, Never> {
    let Ok(capacity) = index(QUEUED_PICTURES);
    let (jobs, receive) = mpsc::sync_channel(capacity);
    let queue = Arc::new(Inbox::new(receive));

    let acquisition = Running::acquire(jobs, name, width, || {
      let worker_queue = Arc::clone(&queue);
      move || match serve(&worker_queue) {
        Ok(()) => {}
        Err(Endless) => drop(worker_queue),
      }
    });

    Ok(match acquisition.run(&mut host) {
      Ok(pool) => Some(Self {
        lifecycle: Lifecycle::Running(pool),
      }),
      Err(_could_not_start_pool) => None,
    })
  }

  pub fn submit(&self, job: impl FnOnce() + Send + 'static) -> Result<(), Never> {
    let jobs = match &self.lifecycle {
      Lifecycle::Running(pool) => &pool.input,
      Lifecycle::Closed => {
        job();
        return Ok(());
      }
    };

    match jobs.send(Box::new(job)) {
      Ok(()) => {}
      Err(unsent) => unsent.0(),
    }

    Ok(())
  }

  pub fn close(mut self, host: &impl Workers) -> Result<(), Failed> {
    self.lifecycle.drain(host)
  }
}

impl Drop for FifoPool {
  fn drop(&mut self) {
    // Even an abandoned decoder owns the handles. Their join callbacks
    // are sufficient when the original executor is no longer borrowed.
    let _closed = self
      .lifecycle
      .drain(&console_core_parallel_execution::Serial);
  }
}

fn serve(queue: &Inbox<Task>) -> Result<(), Endless> {
  iterate(queue, |pending| {
    let job = match pending.next() {
      Ok(job) => job,
      Err(_pool_closed) => return Ok(Step::Halt(())),
    };

    match catch_unwind(AssertUnwindSafe(job)) {
      Ok(()) => {}
      #[cfg_attr(
        dylint_lib = "explicit042_no_leaving_early",
        expect(
          explicit042_no_leaving_early,
          reason = "this preserves the uncaught-panic contract of detached picture jobs: after codec recovery itself panics, readers may already be blocked on unpublished reference rows"
        )
      )]
      Err(_job_failed_to_publish) => std::process::abort(),
    }

    Ok(Step::Again(pending))
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_time::Duration;

  type Occupied = (FifoPool, Vec<mpsc::SyncSender<()>>);

  fn occupied_pool(deadline: Duration) -> Result<Occupied, Box<dyn std::error::Error>> {
    let Ok(started_pool) = FifoPool::start("fifo-test", 2, &crate::HostWorkers::default());
    let pool = match started_pool {
      Some(pool) => pool,
      None => {
        return Err(Box::<dyn std::error::Error>::from(
          "could not start the two FIFO workers",
        ));
      }
    };
    let (started, running) = mpsc::sync_channel(2);
    let mut releases = Vec::new();

    for _ in 0..2 {
      let (release, wait) = mpsc::sync_channel::<()>(0);
      releases.push(release);
      let arrived = started.clone();
      let Ok(()) = pool.submit(move || {
        let _test_may_have_ended = arrived.send(());
        let _released_by_dropping_the_sender = wait.recv_timeout(deadline);
      });
    }

    for _ in 0..2 {
      running.recv_timeout(deadline)?;
    }

    Ok((pool, releases))
  }

  #[test]
  fn older_jobs_can_run_concurrently_and_close_drains_queued_jobs()
  -> Result<(), Box<dyn std::error::Error>> {
    let deadline = Duration::from_secs(5);
    let (pool, mut releases) = occupied_pool(deadline)?;
    let (done, finished) = mpsc::sync_channel(2);

    for index in 0_u32..2 {
      let completed = done.clone();
      let Ok(()) = pool.submit(move || {
        let _test_may_have_ended = completed.send(index);
      });
    }

    drop(releases.pop());

    for index in 0_u32..2 {
      let completed = finished.recv_timeout(deadline)?;

      assert_eq!(completed, index);
    }

    drop(releases);
    drop(pool);

    Ok(())
  }
}
