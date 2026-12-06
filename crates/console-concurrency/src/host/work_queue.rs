//! A bounded FIFO serviced by a fixed set of owned workers.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_parallel_execution::{Failed, Worker, Workers};

use crate::Effect;

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the queue owns admission and shutdown while its bounded workers share the inbox"
  )
)]
pub struct WorkQueue<Job> {
  submit: Option<SyncSender<Job>>,
  workers: Vec<Worker>,
  shared: Arc<Shared<Job>>,
}

struct Shared<Job> {
  receive: Mutex<Receiver<Job>>,
  perform: Box<dyn Fn(Job) + Send + Sync>,
  stopped: AtomicBool,
}

impl<Job: Send + 'static> WorkQueue<Job> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the inbox is shared by the fixed worker set and closed by its sole submitting owner"
    )
  )]
  #[must_use]
  pub fn start<Dependency: Workers>(
    name: &'static str,
    width: NonZeroU32,
    capacity: NonZeroU32,
    perform: impl Fn(Job) + Send + Sync + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |host: &mut Dependency| {
      let Ok(slots) = index(capacity.get());
      let (submit, receive) = sync_channel(slots);
      let mut queue = Self {
        submit: Some(submit),
        workers: Vec::new(),
        shared: Arc::new(Shared {
          receive: Mutex::new(receive),
          perform: Box::new(perform),
          stopped: AtomicBool::new(false),
        }),
      };

      for number in 0..width.get() {
        let inbox = Arc::clone(&queue.shared);
        let worker = host.start(format!("{name}-{number}"), move || match inbox.serve() {
          Ok(()) => {}
          Err(Endless) => drop(inbox),
        })?;
        queue.workers.push(worker);
      }

      Ok(queue)
    }
  }

  pub fn try_submit(&self, job: Job) -> Result<(), TrySendError<Job>> {
    match &self.submit {
      Some(queue) => queue.try_send(job),
      None => Err(TrySendError::Disconnected(job)),
    }
  }
}

impl<Job> WorkQueue<Job> {
  #[doc = "Discard queued jobs and release active workers to finish without waiting."]
  pub fn stop_in_background(mut self) -> Result<(), Never> {
    self.shared.stopped.store(true, Ordering::SeqCst);
    drop(self.submit.take());
    self.workers.clear();

    Ok(())
  }

  pub fn close(mut self) -> Result<(), Failed> {
    self.join()
  }

  fn join(&mut self) -> Result<(), Failed> {
    drop(self.submit.take());
    let mut result = Ok(());

    for worker in self.workers.drain(..) {
      match worker.join() {
        Ok(()) => {}
        Err(fault) => result = Err(fault),
      }
    }

    result
  }
}

impl<Job> Shared<Job> {
  fn serve(&self) -> Result<(), Endless> {
    iterate((), |()| {
      let job = match self.next() {
        Ok(job) => job,
        Err(RecvError) => return Ok(Step::Halt(())),
      };

      match self.stopped.load(Ordering::SeqCst).then_some(()) {
        Some(()) => drop(job),
        None => (self.perform)(job),
      }

      Ok(Step::Again(()))
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    expect(
      explicit057_no_unbounded_wait,
      reason = "the single submitting owner closes the channel on shutdown, releasing the reader and then every other worker; no job holds the receive lock while running"
    )
  )]
  fn next(&self) -> Result<Job, RecvError> {
    let waiting = match self.receive.lock() {
      Ok(waiting) => waiting,
      Err(poisoned) => poisoned.into_inner(),
    };

    waiting.recv()
  }
}

impl<Job> Drop for WorkQueue<Job> {
  fn drop(&mut self) {
    let _closed = self.join();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use std::sync::mpsc::Receiver;
  use std::time::Duration;

  #[test]
  fn an_active_worker_can_queue_one_job_and_returns_excess_work()
  -> Result<(), Box<dyn std::error::Error>> {
    let (release, blocked) = sync_channel::<()>(0);
    let (report, completed) = sync_channel::<u32>(2);
    let queue = HostWorkers::run(WorkQueue::start(
      "bounded test",
      NonZeroU32::MIN,
      NonZeroU32::MIN,
      move |(number, gate): (u32, Option<Receiver<()>>)| {
        let _reported = report.send(number);

        match gate {
          Some(wait) => {
            let _released = wait.recv_timeout(Duration::from_secs(2));
          }
          None => {}
        }
      },
    ))?;

    queue.try_submit((1, Some(blocked)))?;
    let first = completed.recv_timeout(Duration::from_secs(2))?;
    assert_eq!(first, 1);
    queue.try_submit((2, None))?;
    assert!(matches!(
      queue.try_submit((3, None)),
      Err(TrySendError::Full((3, None)))
    ));
    release.send(())?;
    let second = completed.recv_timeout(Duration::from_secs(2))?;
    assert_eq!(second, 2);
    assert_eq!(queue.close(), Ok(()));

    Ok(())
  }
}
