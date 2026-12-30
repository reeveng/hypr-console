//! A bounded FIFO serviced by a fixed set of owned workers.

use std::num::NonZeroU32;
use std::sync::mpsc::{TrySendError, sync_channel};
use std::sync::{Arc, OnceLock};

use super::inbox::Inbox;
use super::lifecycle::{Lifecycle, Running};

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
  lifecycle: Lifecycle<Job, Vec<Worker>>,
  shared: Arc<Shared<Job>>,
}

struct Shared<Job> {
  receive: Inbox<Job>,
  perform: Box<dyn Fn(Job) + Send + Sync>,
  cancellation: OnceLock<DiscardQueued>,
}

struct DiscardQueued;

impl<Job: Send + 'static> WorkQueue<Job> {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the inbox is shared by the fixed worker set and closed by its sole submitting owner"
    )
  )]
  #[must_use = "this effect does nothing until it is run"]
  pub fn start<Dependency: Workers>(
    name: &'static str,
    width: NonZeroU32,
    capacity: NonZeroU32,
    perform: impl Fn(Job) + Send + Sync + 'static,
  ) -> impl Effect<Self, Dependency::StartError, Dependency> {
    move |host: &mut Dependency| {
      let Ok(slots) = index(capacity.get());
      let (submit, receive) = sync_channel(slots);
      let shared = Arc::new(Shared {
        receive: Inbox::new(receive),
        perform: Box::new(perform),
        cancellation: OnceLock::new(),
      });
      let acquisition = Running::acquire(submit, name, width.get(), || {
        let inbox = Arc::clone(&shared);
        move || match inbox.serve() {
          Ok(()) => {}
          Err(Endless) => drop(inbox),
        }
      });
      let pool = acquisition.run(host)?;
      Ok(Self {
        lifecycle: Lifecycle::Running(pool),
        shared,
      })
    }
  }

  pub fn try_submit(&self, job: Job) -> Result<(), TrySendError<Job>> {
    self.lifecycle.submit(job)
  }
}

impl<Job> WorkQueue<Job> {
  #[doc = "Discard queued jobs and release active workers to finish without waiting."]
  pub fn stop_in_background(mut self) -> Result<(), Never> {
    let DiscardQueued = self.shared.cancellation.get_or_init(|| DiscardQueued);
    let Ok(detached) = self.lifecycle.stop();
    drop(detached);

    Ok(())
  }

  #[doc = "Stop accepting work and join every worker through the supplied executor, even after a failed join."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn drain<Executor: Workers>(mut self) -> impl Effect<(), Failed, Executor> {
    move |host: &mut Executor| self.lifecycle.drain(host)
  }

  pub fn close(self) -> Result<(), Failed> {
    super::HostWorkers::run(self.drain())
  }
}

impl<Job> Shared<Job> {
  fn serve(&self) -> Result<(), Endless> {
    iterate((), |()| {
      let job = match self.receive.next() {
        Ok(job) => job,
        Err(std::sync::mpsc::RecvError) => return Ok(Step::Halt(())),
      };

      match self.cancellation.get() {
        Some(DiscardQueued) => drop(job),
        None => (self.perform)(job),
      }

      Ok(Step::Again(()))
    })
  }
}

impl<Job> Drop for WorkQueue<Job> {
  fn drop(&mut self) {
    match self.lifecycle {
      Lifecycle::Closed => return,
      Lifecycle::Running(_) => {}
    }

    let _closed = console_core_state_machine::portable::run_on_drop(
      |queue: &mut Self| queue.lifecycle.drain(&super::HostWorkers::default()),
      self,
      "a queue dropped without close still owns the accepted jobs and must drain and reap its workers",
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::Duration;
  use std::sync::mpsc::{Receiver, SyncSender};

  #[test]
  fn drain_and_failed_startup_join_all_workers_even_when_the_first_join_fails()
  -> Result<(), Box<dyn std::error::Error>> {
    use std::cell::Cell;
    use std::io;

    #[derive(Default)]
    struct Executor {
      joins: Cell<u32>,
      fail_at: Option<String>,
    }

    impl Workers for Executor {
      type StartError = io::Error;

      fn parallelism(&self) -> Result<NonZeroU32, Never> {
        Ok(NonZeroU32::MIN.within_limits_add(1))
      }

      fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
        match self.fail_at.as_deref().map(|at| at.cmp(&name)) {
          Some(std::cmp::Ordering::Equal) => Err(io::Error::other(name)),
          Some(std::cmp::Ordering::Less | std::cmp::Ordering::Greater) | None => {
            HostWorkers::default().start(name, work)
          }
        }
      }

      fn join(&self, worker: Worker) -> Result<(), Failed> {
        worker.join()?;
        self.joins.set(self.joins.get().within_limits_add(1));

        match self.joins.get() {
          1 => Err(Failed),
          _ => Ok(()),
        }
      }
    }

    let mut executor = Executor::default();
    let Ok(width) = executor.parallelism();
    let pool = WorkQueue::start("drain", width, NonZeroU32::MIN, |()| {}).run(&mut executor)?;
    let shutdown = pool.drain();
    assert_eq!(executor.joins.get(), 0);
    assert_eq!(shutdown.run(&mut executor), Err(Failed));
    assert_eq!(executor.joins.get(), 2);

    let mut partial = Executor {
      joins: Cell::new(0),
      fail_at: Some(String::from("partial-2")),
    };
    let start = WorkQueue::start(
      "partial",
      width.within_limits_add(1),
      NonZeroU32::MIN,
      |()| {},
    );

    match start.run(&mut partial) {
      Err(fault) => assert_eq!(fault.to_string(), "partial-2"),
      Ok(_pool) => return Err(Box::<dyn std::error::Error>::from("partial pool accepted")),
    }

    assert_eq!(partial.joins.get(), 2);

    Ok(())
  }

  #[derive(Debug)]
  enum Task {
    Hold(Receiver<()>),
    Report(SyncSender<()>),
  }

  fn discard_queue(
    report: SyncSender<()>,
    timeout: Duration,
  ) -> std::io::Result<WorkQueue<Task>> {
    HostWorkers::run(WorkQueue::start(
      "discard test",
      NonZeroU32::MIN,
      NonZeroU32::MIN,
      move |job| match job {
        Task::Hold(wait) => {
          let _reported = report.send(());
          let _released = wait.recv_timeout(timeout);
        }
        Task::Report(ran) => {
          let _reported = ran.send(());
        }
      },
    ))
  }

  #[test]
  fn stopping_in_background_discards_queued_work_after_the_active_job()
  -> Result<(), Box<dyn std::error::Error>> {
    let (release, blocked) = sync_channel(0);
    let (report, active) = sync_channel(0);
    let (work_ran, observed) = sync_channel(1);
    let timeout = Duration::from_secs(2);
    let queue = discard_queue(report, timeout)?;
    queue.try_submit(Task::Hold(blocked))?;
    active.recv_timeout(timeout)?;
    queue.try_submit(Task::Report(work_ran))?;
    let Ok(()) = queue.stop_in_background();
    release.send(())?;
    assert_eq!(
      observed.recv_timeout(timeout),
      Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
    );
    Ok(())
  }

  type NumberedJob = (u32, Option<Receiver<()>>);

  fn occupied_queue(
    report: SyncSender<u32>,
    blocked: Receiver<()>,
  ) -> Result<WorkQueue<NumberedJob>, Box<dyn std::error::Error>> {
    let queue = HostWorkers::run(WorkQueue::start(
      "bounded test",
      NonZeroU32::MIN,
      NonZeroU32::MIN,
      move |(number, gate): NumberedJob| {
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
    Ok(queue)
  }

  #[test]
  fn an_active_worker_can_queue_one_job_and_returns_excess_work()
  -> Result<(), Box<dyn std::error::Error>> {
    let (release, blocked) = sync_channel::<()>(0);
    let (report, completed) = sync_channel::<u32>(2);
    let queue = occupied_queue(report, blocked)?;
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
    assert_eq!(HostWorkers::run(queue.drain()), Ok(()));

    Ok(())
  }
}
