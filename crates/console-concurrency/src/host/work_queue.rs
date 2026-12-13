//! A bounded FIFO serviced by a fixed set of owned workers.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU8, Ordering};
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
  state: AtomicU8,
}

enum QueueState {
  Running,
  Draining,
  Discarding,
}

impl QueueState {
  const RUNNING: u8 = 0;
  const DRAINING: u8 = 1;
  const DISCARDING: u8 = 2;

  fn load(state: &AtomicU8) -> Result<Self, Never> {
    Ok(match state.load(Ordering::SeqCst) {
      Self::RUNNING => Self::Running,
      Self::DRAINING => Self::Draining,
      _ => Self::Discarding,
    })
  }

  fn store(self, state: &AtomicU8) -> Result<(), Never> {
    let value = match self {
      Self::Running => Self::RUNNING,
      Self::Draining => Self::DRAINING,
      Self::Discarding => Self::DISCARDING,
    };
    state.store(value, Ordering::SeqCst);

    Ok(())
  }
}

impl<Job> Shared<Job> {
  fn begin_draining(&self) -> Result<(), Never> {
    let Ok(state) = QueueState::load(&self.state);

    match state {
      QueueState::Running => QueueState::Draining.store(&self.state),
      QueueState::Draining | QueueState::Discarding => Ok(()),
    }
  }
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
          state: AtomicU8::new(QueueState::RUNNING),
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
    let Ok(()) = QueueState::Discarding.store(&self.shared.state);
    drop(self.submit.take());
    self.workers.clear();

    Ok(())
  }

  pub fn close(mut self) -> Result<(), Failed> {
    self.join()
  }

  fn join(&mut self) -> Result<(), Failed> {
    let Ok(()) = self.shared.begin_draining();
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

      let Ok(state) = QueueState::load(&self.state);

      match state {
        QueueState::Discarding => drop(job),
        QueueState::Running | QueueState::Draining => (self.perform)(job),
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
  use console_core_time::Duration;
  use std::sync::mpsc::Receiver;

  #[test]
  fn stopping_in_background_discards_queued_work_after_the_active_job()
  -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Debug)]
    enum Job {
      Hold(Receiver<()>),
      Report(SyncSender<()>),
    }

    let (release, blocked) = sync_channel(0);
    let (report, active) = sync_channel(0);
    let (work_ran, observed) = sync_channel(1);
    let timeout = Duration::from_secs(2);
    let queue = HostWorkers::run(WorkQueue::start(
      "discard test",
      NonZeroU32::MIN,
      NonZeroU32::MIN,
      move |job| match job {
        Job::Hold(wait) => {
          let _reported = report.send(());
          let _released = wait.recv_timeout(timeout);
        }
        Job::Report(ran) => {
          let _reported = ran.send(());
        }
      },
    ))?;

    queue.try_submit(Job::Hold(blocked))?;
    active.recv_timeout(timeout)?;
    queue.try_submit(Job::Report(work_ran))?;
    let Ok(()) = queue.stop_in_background();
    release.send(())?;
    assert_eq!(
      observed.recv_timeout(timeout),
      Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
    );
    Ok(())
  }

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
