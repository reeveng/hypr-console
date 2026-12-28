//! The sole sender gates admission. Close it before joining any worker,
//! including when only part of a pool started.
use console_core_never::Never;
use console_core_parallel_execution::{Failed, Worker, Workers};
use std::sync::mpsc::{SyncSender, TrySendError};

pub(super) struct Running<Job, Group> {
  pub(super) input: SyncSender<Job>,
  pub(super) workers: Group,
}

pub(super) enum Lifecycle<Job, Group> {
  Running(Running<Job, Group>),
  Closed,
}

impl<Job, Group: IntoIterator<Item = Worker>> Lifecycle<Job, Group> {
  pub(super) fn submit(&self, job: Job) -> Result<(), TrySendError<Job>> {
    match self {
      Self::Running(active) => active.input.try_send(job),
      Self::Closed => Err(TrySendError::Disconnected(job)),
    }
  }

  #[doc = "Transfer the handles once. A detached shutdown drops them here."]
  pub(super) fn stop(&mut self) -> Result<Option<Group>, Never> {
    Ok(match std::mem::replace(self, Self::Closed) {
      Self::Running(active) => {
        drop(active.input);
        Some(active.workers)
      }
      Self::Closed => None,
    })
  }

  pub(super) fn drain(&mut self, host: &impl Workers) -> Result<(), Failed> {
    let Ok(group) = self.stop();
    let mut result = Ok(());

    for worker in group.into_iter().flatten() {
      match host.join(worker) {
        Ok(()) => {}
        Err(fault) => result = Err(fault),
      }
    }

    result
  }
}

impl<Job> Running<Job, Vec<Worker>> {
  #[doc = "Only a complete pool can transfer its sender to the caller."]
  pub(super) fn acquire<Host: Workers, Work: FnOnce() + Send + 'static>(
    host: &Host,
    input: SyncSender<Job>,
    name: &str,
    width: u32,
    task: impl Fn() -> Work,
  ) -> Result<Self, Host::StartError> {
    let mut pool = Self {
      input,
      workers: Vec::new(),
    };

    for number in 0..width {
      match host.start(format!("{name}-{number}"), task()) {
        Ok(worker) => pool.workers.push(worker),
        Err(fault) => {
          let _cleanup = Lifecycle::Running(pool).drain(host);
          return Err(fault);
        }
      }
    }

    Ok(pool)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use std::sync::mpsc::{TryRecvError, sync_channel};

  #[test]
  fn close_revokes_admission_and_transfers_the_handles_once() -> Result<(), TrySendError<u32>> {
    let (input, receive) = sync_channel(1);
    let mut owner = Lifecycle::Running(Running {
      input,
      workers: Vec::<Worker>::new(),
    });
    owner.submit(1)?;
    assert!(matches!(owner.stop(), Ok(Some(_))));
    assert_eq!(owner.submit(2), Err(TrySendError::Disconnected(2)));
    assert_eq!(receive.try_recv(), Ok(1));
    assert_eq!(receive.try_recv(), Err(TryRecvError::Disconnected));
    assert!(matches!(owner.stop(), Ok(None)));
    assert_eq!(owner.drain(&HostWorkers::default()), Ok(()));
    Ok(())
  }
}
