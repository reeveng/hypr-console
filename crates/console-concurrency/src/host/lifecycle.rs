//! The sole sender gates admission. Close it before joining any worker,
//! including when only part of a pool started.
use console_core_never::Never;
use console_core_parallel_execution::{Failed, Worker, Workers};
use console_core_state_machine::portable::{Effect, try_fold};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use std::sync::mpsc::{SyncSender, TrySendError};

pub(super) struct Running<Job, Group> {
  pub(super) input: SyncSender<Job>,
  pub(super) workers: Group,
}

#[derive(Default)]
pub(super) enum Lifecycle<Job, Group> {
  Running(Running<Job, Group>),
  #[default]
  Closed,
}

pub(super) enum Shutdown<Job, Group> {
  Stop,
  Rollback(Running<Job, Group>),
}

pub(super) struct Disconnect<Job, Group>(Running<Job, Group>);

impl<Job, Group> EffectDependencies for Disconnect<Job, Group> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Scheduler])
  }
}

type Transition<Job, Group> = SingleTransition<Lifecycle<Job, Group>, Disconnect<Job, Group>>;

#[doc = "Owner = The queue owner or a refused acquisition owns the sole sender and all handles."]
#[doc = "Lifetime = 1 worker group until stop, rollback or owner drop"]
#[doc = "Cost = 1 sender transfer and at most one join per acquired handle"]
#[doc = "Failure = Disconnect first and continue cleanup after any failed join."]
#[doc = "Recovery = A new acquisition owns a fresh channel and worker group."]
#[doc = "Late events = Closed refuses submissions and repeated stops transfer nothing."]
#[doc = "Authorize Initialize by queue owner -> none"]
#[doc = "Authorize Stop by queue owner -> Disconnect"]
#[doc = "Authorize Rollback by failed acquisition -> Disconnect"]
impl<Job, Group> SingleEffectMachine for Lifecycle<Job, Group> {
  type Input = ();
  type State = Self;
  type Request = Shutdown<Job, Group>;
  type Effect = Disconnect<Job, Group>;

  fn initialize((): &(), previous: Option<Self::State>) -> Result<Transition<Job, Group>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(held) => held,
        None => Self::Closed,
      },
      effect: None,
    })
  }

  fn handle(state: Self::State, request: Self::Request) -> Result<Transition<Job, Group>, Never> {
    let (next, effect) = match (state, request) {
      (Self::Running(active), Shutdown::Stop) => (Self::Closed, Some(Disconnect(active))),
      (Self::Closed, Shutdown::Stop) => (Self::Closed, None),
      (owner @ (Self::Running(_) | Self::Closed), Shutdown::Rollback(partial)) => {
        (owner, Some(Disconnect(partial)))
      }
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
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
    self.disconnect(Shutdown::Stop)
  }

  fn disconnect(&mut self, request: Shutdown<Job, Group>) -> Result<Option<Group>, Never> {
    let Ok(effect) = Self::apply_to(self, request);
    Ok(match effect {
      Some(Disconnect(active)) => {
        drop(active.input);
        Some(active.workers)
      }
      None => None,
    })
  }

  pub(super) fn drain(&mut self, host: &impl Workers) -> Result<(), Failed> {
    self.finish(Shutdown::Stop, host)
  }

  fn finish(&mut self, request: Shutdown<Job, Group>, host: &impl Workers) -> Result<(), Failed> {
    let Ok(group) = self.disconnect(request);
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
  #[must_use = "no workers start until the acquisition runs"]
  pub(super) fn acquire<Host: Workers, Work: FnOnce() + Send + 'static>(
    input: SyncSender<Job>,
    name: &str,
    width: u32,
    task: impl Fn() -> Work,
  ) -> impl Effect<Self, Host::StartError, Host> {
    let initial = Self {
      input,
      workers: Vec::new(),
    };

    try_fold(0..width, initial, move |mut pool, number| {
      let work = task();
      move |host: &mut Host| match host.start(format!("{name}-{number}"), work) {
        Ok(worker) => {
          pool.workers.push(worker);
          Ok(pool)
        }
        Err(fault) => Err((pool, fault)),
      }
    })
    .catch_error(|(pool, fault)| {
      move |host: &mut Host| {
        let _cleanup = Lifecycle::Closed.finish(Shutdown::Rollback(pool), host);
        Err(fault)
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::HostWorkers;
  use std::sync::mpsc::{TryRecvError, sync_channel};

  #[test]
  fn cancelling_an_unrun_acquisition_never_builds_a_worker_task() {
    let (input, receive) = sync_channel::<()>(1);
    let (report, started) = sync_channel(1);
    let acquisition = Running::acquire::<HostWorkers, _>(input, "cancel", 2, || {
      let _built = report.try_send(());
      || ()
    });
    drop(acquisition);
    assert_eq!(started.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(receive.try_recv(), Err(TryRecvError::Disconnected));
  }

  #[test]
  fn rollback_never_revokes_an_existing_owner() -> Result<(), TrySendError<u32>> {
    let (input, receive) = sync_channel(1);
    let mut owner = Lifecycle::Running(Running {
      input,
      workers: Vec::<Worker>::new(),
    });
    let (provisional, rejected) = sync_channel(1);
    let rollback = Shutdown::Rollback(Running {
      input: provisional,
      workers: Vec::new(),
    });
    let Ok(effect) = Lifecycle::apply_to(&mut owner, rollback);
    assert_eq!(rejected.try_recv(), Err(TryRecvError::Empty));
    drop(effect);
    assert_eq!(rejected.try_recv(), Err(TryRecvError::Disconnected));
    owner.submit(1)?;
    assert_eq!(receive.try_recv(), Ok(1));
    Ok(())
  }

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
