//! Process-owned workers for panel effects that may outlive a surface.

use console_core_time::Duration;
use std::io;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::TrySendError;
use std::sync::{Mutex, TryLockError};

use console_concurrency::{HostWorkers, WorkQueue};
use console_program_lifetime::Defect;
use console_waiting::{Schedule, clock::LiveClock, until_some};

type Work = Box<dyn FnOnce() + Send>;

pub(crate) struct ProcessJobs {
  pub(crate) background: Jobs,
  pub(crate) commands: Jobs,
  pub(crate) tasks: Jobs,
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
  background: Jobs {
    name: "panel background job",
    queue: Mutex::new(None),
  },
  commands: Jobs {
    name: "panel command",
    queue: Mutex::new(None),
  },
  tasks: Jobs {
    name: "panel task",
    queue: Mutex::new(None),
  },
};

pub(crate) struct Jobs {
  name: &'static str,
  queue: Mutex<Option<WorkQueue<Work>>>,
}

impl Jobs {
  pub(crate) fn submit(&self, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(2), Duration::from_millis(10));
    let Ok(acquired) = LiveClock::run(until_some(patience, || {
      Ok(match self.queue.try_lock() {
        Ok(guard) => Some(Ok(guard)),
        Err(TryLockError::Poisoned(_state)) => Some(Err(io::ErrorKind::BrokenPipe)),
        Err(TryLockError::WouldBlock) => None,
      })
    }));
    let available = acquired.ok_or(io::ErrorKind::WouldBlock)?;
    let mut queue = available?;

    let workers = match &mut *queue {
      Some(workers) => workers,
      empty @ None => {
        let name = self.name;
        let width = match NonZeroU32::new(4) {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => NonZeroU32::MIN,
        };
        let capacity = match NonZeroU32::new(16) {
          ::core::option::Option::Some(present) => present,
          ::core::option::Option::None => NonZeroU32::MIN,
        };
        let started =
          HostWorkers::run(WorkQueue::start(name, width, capacity, move |job: Work| {
            match catch_unwind(AssertUnwindSafe(job)) {
              Ok(()) => {}
              Err(panic) => {
                console_core_logging::error!("{name}: background work {}", Defect::Panic(panic))
              }
            }
          }))?;
        empty.insert(started)
      }
    };

    match workers.try_submit(Box::new(work)) {
      Ok(()) => Ok(()),
      Err(TrySendError::Full(_)) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
      Err(TrySendError::Disconnected(_)) => {
        *queue = None;
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
      }
    }
  }
}
