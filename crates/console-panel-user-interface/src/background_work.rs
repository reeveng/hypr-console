//! Process-owned workers for panel effects that may outlive a surface.

use console_core_time::Duration;
use std::io;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::TrySendError;
use std::sync::{Mutex, MutexGuard, TryLockError};

use console_concurrency::{HostWorkers, WorkQueue};
use console_core_state_machine::portable::Effect;
use console_program_lifetime::Defect;
use console_waiting::{Schedule, clock::LiveClock, until_some};

type Work = Box<dyn FnOnce() + Send>;

pub(crate) struct ProcessJobs {
  workers: std::sync::LazyLock<HostWorkers>,
  pub(crate) background: BackgroundTasks,
  pub(crate) commands: BackgroundTasks,
  pub(crate) tasks: BackgroundTasks,
}

impl ProcessJobs {
  pub(crate) fn run<Value, Fault>(
    &'static self,
    effect: impl Effect<Value, Fault, &'static HostWorkers>,
  ) -> Result<Value, Fault> {
    let mut workers = &*self.workers;
    effect.run(&mut workers)
  }
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "the process owns these fixed queues and providers submit work without selecting or replacing their configuration"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "submitted work can finish after any one panel closes or reopens, so the queues belong to this process rather than to a panel surface"
  )
)]
pub(crate) static PROCESS_JOBS: ProcessJobs = ProcessJobs {
  workers: std::sync::LazyLock::new(HostWorkers::default),
  background: BackgroundTasks {
    name: "panel background job",
    queue: Mutex::new(None),
  },
  commands: BackgroundTasks {
    name: "panel command",
    queue: Mutex::new(None),
  },
  tasks: BackgroundTasks {
    name: "panel task",
    queue: Mutex::new(None),
  },
};

pub(crate) struct BackgroundTasks {
  name: &'static str,
  queue: Mutex<Option<WorkQueue<Work>>>,
}

pub(crate) struct Pool {
  clock: LiveClock,
  workers: &'static HostWorkers,
}

impl Pool {
  pub(crate) fn run<Value, Fault>(
    effect: impl Effect<Value, Fault, Self>,
  ) -> Result<Value, Fault> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub(crate) fn acquire<Fault>() -> impl Effect<Self, Fault, ()> {
    |_: &mut ()| {
      let Ok(clock) = LiveClock::started();

      Ok(Self {
        clock,
        workers: &PROCESS_JOBS.workers,
      })
    }
  }
}

impl BackgroundTasks {
  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn submit(
    &self,
    work: impl FnOnce() + Send + 'static,
  ) -> impl Effect<(), io::Error, Pool> {
    move |pool: &mut Pool| self.enqueue(Box::new(work), pool)
  }

  fn enqueue(&self, work: Work, host: &mut Pool) -> io::Result<()> {
    let mut queue = self.acquire(host)?;
    let workers = match &mut *queue {
      Some(workers) => workers,
      empty @ None => {
        let started = self.start(host)?;
        empty.insert(started)
      }
    };

    let sent = workers.try_submit(work);
    Self::submitted(sent, queue, host)
  }

  fn submitted(
    sent: Result<(), TrySendError<Work>>,
    mut queue: MutexGuard<'_, Option<WorkQueue<Work>>>,
    host: &mut Pool,
  ) -> io::Result<()> {
    match sent {
      Ok(()) => Ok(()),
      Err(TrySendError::Full(_)) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Err(TrySendError::Disconnected(_)) => {
        let disconnected = queue.take();
        drop(queue);
        Self::drain(disconnected, host)
      }
    }
  }

  fn acquire(&self, host: &mut Pool) -> io::Result<MutexGuard<'_, Option<WorkQueue<Work>>>> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(2), Duration::from_millis(10));
    let Ok(acquired) = until_some(patience, || {
      Ok(match self.queue.try_lock() {
        Ok(guard) => Some(Ok(guard)),
        Err(TryLockError::Poisoned(_state)) => Some(Err(io::ErrorKind::BrokenPipe)),
        Err(TryLockError::WouldBlock) => None,
      })
    })
    .run(&mut host.clock);
    let available = acquired.ok_or(io::ErrorKind::WouldBlock)?;
    available.map_err(io::Error::from)
  }

  fn start(&self, host: &mut Pool) -> io::Result<WorkQueue<Work>> {
    let name = self.name;
    let Ok((width, capacity)) = Self::enqueue_width();
    WorkQueue::start(name, width, capacity, move |job: Work| {
      match catch_unwind(AssertUnwindSafe(job)) {
        Ok(()) => {}
        Err(panic) => {
          console_core_logging::error!("{name}: background work {}", Defect::Panic(panic))
        }
      }
    })
    .run(&mut host.workers)
  }

  fn drain(disconnected: Option<WorkQueue<Work>>, host: &mut Pool) -> io::Result<()> {
    match disconnected {
      Some(pool) => {
        let _disconnected = pool.drain().run(&mut host.workers);
      }
      None => {}
    }

    Err(io::Error::from(io::ErrorKind::BrokenPipe))
  }

  fn enqueue_width()
  -> Result<(std::num::NonZero<u32>, std::num::NonZero<u32>), console_core_never::Never> {
    let width = match NonZeroU32::new(4) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => NonZeroU32::MIN,
    };
    let capacity = match NonZeroU32::new(16) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => NonZeroU32::MIN,
    };
    Ok((width, capacity))
  }
}
