//! One nonblocking poll of a privately held process group. Only the owner
//! can submit a request. Each reply is delivered inline on the same borrow.
//! The caller's deadline governs subsequent polls.

use crate::{Effect, Exit};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use rustix::io::Errno;
use std::io;
use std::process::ExitStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
  Running,
  Reaping,
  Reaped(ExitStatus),
  Lost,
}

pub(super) trait Cleanup {
  fn stop_group(&mut self) -> io::Result<()>;

  fn abandon(&mut self) -> Result<(), Never>;
}

pub(super) trait Group: Cleanup {
  fn inspect(&mut self) -> io::Result<Exit>;

  fn reap(&mut self) -> io::Result<ExitStatus>;
}

enum Poll {
  Inspecting,
  Stopping,
  Reaping,
  Finished(Phase),
  Failed(Phase, io::Error),
}

enum Reply {
  Observed(io::Result<Exit>),
  Stopped(io::Result<()>),
  Collected(io::Result<ExitStatus>),
}

enum Work {
  Inspect,
  Stop,
  Reap,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Inspect | Self::Stop | Self::Reap => &[Service::Process],
    })
  }
}

type Turn = SingleTransition<Poll, Work>;

#[doc = "Owner = The fork guard exclusively owns the leader and group."]
#[doc = "Lifetime = 1 synchronous poll within the caller's command deadline."]
#[doc = "Cost = 3 operations at most, one inspection, group stop and reap."]
#[doc = "Failure = A failed stop never authorizes reaping. Keep the retry phase."]
#[doc = "Recovery = Retry collection without signalling a stopped group. ECHILD retires ownership permanently."]
#[doc = "Late events = Only the reply for the current phase can advance it."]
#[doc = "Authorize Initialize by fork guard -> Inspect, Reap"]
#[doc = "Authorize Observed by process descriptor -> Stop"]
#[doc = "Authorize Stopped by group supervisor -> Reap"]
#[doc = "Authorize Collected by child owner -> none"]
impl SingleEffectMachine for Poll {
  type Input = Phase;
  type State = Self;
  type Request = Reply;
  type Effect = Work;

  fn initialize(phase: &Phase, _: Option<Self>) -> Result<Turn, Never> {
    match phase {
      Phase::Running => Self::Inspecting.issue(Work::Inspect),
      Phase::Reaping => Self::Reaping.issue(Work::Reap),
      Phase::Reaped(_) | Phase::Lost => Self::Finished(*phase).settle(),
    }
  }

  fn handle(state: Self, request: Reply) -> Result<Turn, Never> {
    match (state, request) {
      (Self::Inspecting, Reply::Observed(result)) => Self::observed(result),
      (Self::Stopping, Reply::Stopped(Ok(()))) => Self::Reaping.issue(Work::Reap),
      (Self::Stopping, Reply::Stopped(Err(fault))) => Self::failed(Phase::Running, fault),
      (Self::Reaping, Reply::Collected(result)) => Self::collected(result),
      (unchanged, Reply::Observed(_) | Reply::Stopped(_) | Reply::Collected(_)) => {
        unchanged.settle()
      }
    }
  }
}

impl Poll {
  fn issue(self, work: Work) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: Some(work),
    })
  }

  fn settle(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn observed(result: io::Result<Exit>) -> Result<Turn, Never> {
    match result {
      Ok(Exit::Pending) => Self::Finished(Phase::Running).settle(),
      Ok(Exit::Exited) => Self::Stopping.issue(Work::Stop),
      Err(fault) => Self::failed(Phase::Running, fault),
    }
  }

  fn collected(result: io::Result<ExitStatus>) -> Result<Turn, Never> {
    match result {
      Ok(status) => Self::Finished(Phase::Reaped(status)).settle(),
      Err(fault) => Self::failed(Phase::Reaping, fault),
    }
  }

  fn failed(retry: Phase, fault: io::Error) -> Result<Turn, Never> {
    let next = match Errno::from_io_error(&fault) {
      Some(Errno::CHILD) => Phase::Lost,
      Some(_) | None => retry,
    };

    Self::Failed(next, fault).settle()
  }
}

#[must_use = "the group is touched only when the effect runs"]
fn perform<G: Group>(work: Work) -> impl Effect<Reply, Never, G> {
  move |group: &mut G| {
    Ok(match work {
      Work::Inspect => Reply::Observed(group.inspect()),
      Work::Stop => Reply::Stopped(group.stop_group()),
      Work::Reap => Reply::Collected(group.reap()),
    })
  }
}

impl Phase {
  #[must_use = "run one nonblocking process poll"]
  pub(super) fn poll<G: Group>(&mut self) -> impl Effect<Option<ExitStatus>, io::Error, G> {
    move |group: &mut G| {
      let result = Poll::program(*self, None, 3, perform).run(group);

      match result {
        Ok(Poll::Finished(next)) => {
          *self = next;
          self.status()
        }
        Ok(Poll::Failed(retry, fault)) => {
          *self = retry;
          Err(fault)
        }
        Ok(Poll::Inspecting | Poll::Stopping | Poll::Reaping) | Err(_) => {
          Err(io::Error::other("incomplete process group poll"))
        }
      }
    }
  }

  fn status(self) -> io::Result<Option<ExitStatus>> {
    match self {
      Self::Running | Self::Reaping => Ok(None),
      Self::Reaped(status) => Ok(Some(status)),
      Self::Lost => Err(io::Error::from(Errno::CHILD)),
    }
  }

  #[must_use = "run before dropping the leader"]
  pub(super) fn cancel<G: Cleanup>(self) -> impl Effect<(), Never, G> {
    move |group: &mut G| match self {
      Self::Running => cancel_running(group),
      Self::Reaping => group.abandon(),
      Self::Reaped(_) | Self::Lost => Ok(()),
    }
  }
}

fn cancel_running(group: &mut impl Cleanup) -> Result<(), Never> {
  match final_stop(group) {
    Ok(()) => group.abandon(),
    Err(fault) => match Errno::from_io_error(&fault) {
      Some(Errno::CHILD) => Ok(()),
      Some(_) | None => {
        console_core_logging::warn!("could not stop process group during cleanup: {fault}");
        group.abandon()
      }
    },
  }
}

fn final_stop(group: &mut impl Cleanup) -> io::Result<()> {
  let fault = match group.stop_group() {
    Ok(()) => return Ok(()),
    Err(fault) => fault,
  };

  match Errno::from_io_error(&fault) {
    Some(Errno::INTR | Errno::AGAIN) => group.stop_group(),
    Some(_) | None => Err(fault),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::VecDeque;

  #[derive(Debug, PartialEq, Eq)]
  enum Call {
    Inspect,
    Stop,
    Reap,
    Abandon,
  }

  struct Script {
    calls: Vec<Call>,
    probe: io::Result<Exit>,
    stop_faults: VecDeque<Errno>,
    collection: io::Result<ExitStatus>,
  }

  impl Script {
    fn new() -> Result<Self, Never> {
      Ok(Self {
        calls: Vec::new(),
        probe: Ok(Exit::Pending),
        stop_faults: VecDeque::new(),
        collection: Err(io::Error::from(io::ErrorKind::Interrupted)),
      })
    }
  }

  impl Cleanup for Script {
    fn stop_group(&mut self) -> io::Result<()> {
      self.calls.push(Call::Stop);

      match self.stop_faults.pop_front() {
        Some(fault) => Err(io::Error::from(fault)),
        None => Ok(()),
      }
    }

    fn abandon(&mut self) -> Result<(), Never> {
      self.calls.push(Call::Abandon);
      Ok(())
    }
  }

  impl Group for Script {
    fn inspect(&mut self) -> io::Result<Exit> {
      self.calls.push(Call::Inspect);
      std::mem::replace(&mut self.probe, Ok(Exit::Pending))
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
      self.calls.push(Call::Reap);
      std::mem::replace(
        &mut self.collection,
        Err(io::Error::from(io::ErrorKind::InvalidInput)),
      )
    }
  }

  #[test]
  fn inspection_failure_or_pending_exit_cannot_authorize_a_group_signal() -> io::Result<()> {
    let Ok(mut group) = Script::new();
    let mut phase = Phase::Running;
    drop(phase.poll::<Script>());
    assert!(group.calls.is_empty());
    let pending = phase.poll().run(&mut group)?;
    assert_eq!(pending, None);
    group.probe = Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(
      phase.poll().run(&mut group).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(phase, Phase::Running);
    assert_eq!(group.calls, [Call::Inspect, Call::Inspect]);
    let Ok(()) = phase.cancel().run(&mut group);
    assert_eq!(
      group.calls,
      [Call::Inspect, Call::Inspect, Call::Stop, Call::Abandon]
    );
    Ok(())
  }

  #[test]
  fn stop_failure_keeps_the_leader_unreaped_for_cleanup() {
    let Ok(mut group) = Script::new();
    group.probe = Ok(Exit::Exited);
    group.stop_faults.push_back(Errno::PERM);
    let mut phase = Phase::Running;
    assert_eq!(
      phase.poll().run(&mut group).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(phase, Phase::Running);
    assert_eq!(group.calls, [Call::Inspect, Call::Stop]);
    let Ok(()) = phase.cancel().run(&mut group);
    assert_eq!(
      group.calls,
      [Call::Inspect, Call::Stop, Call::Stop, Call::Abandon]
    );
  }

  #[test]
  fn failed_collection_retries_only_the_reap_and_caches_the_receipt() -> io::Result<()> {
    let Ok(mut group) = Script::new();
    group.probe = Ok(Exit::Exited);
    let mut phase = Phase::Running;
    assert_eq!(
      phase.poll().run(&mut group).map_err(|fault| fault.kind()),
      Err(io::ErrorKind::Interrupted)
    );
    assert_eq!(phase, Phase::Reaping);
    assert_eq!(group.calls, [Call::Inspect, Call::Stop, Call::Reap]);
    let status = ExitStatus::default();
    group.collection = Ok(status);
    let collected = phase.poll().run(&mut group)?;
    assert_eq!(collected, Some(status));
    let repeated = phase.poll().run(&mut group)?;
    assert_eq!(repeated, collected);
    let Ok(()) = phase.cancel().run(&mut group);
    assert_eq!(
      group.calls,
      [Call::Inspect, Call::Stop, Call::Reap, Call::Reap]
    );
    Ok(())
  }

  #[test]
  fn dropping_during_reap_does_not_signal_the_group_twice() {
    let Ok(mut group) = Script::new();
    let Ok(()) = Phase::Reaping.cancel().run(&mut group);
    assert_eq!(group.calls, [Call::Abandon]);
  }

  #[test]
  fn inspection_losing_the_child_retires_all_numeric_signals() {
    let Ok(mut group) = Script::new();
    group.probe = Err(io::Error::from(Errno::CHILD));
    let Ok(()) = check_lost(group, &[Call::Inspect]);
  }

  #[test]
  fn losing_the_child_while_reaping_never_kills_a_replacement() {
    let Ok(mut group) = Script::new();
    group.probe = Ok(Exit::Exited);
    group.collection = Err(io::Error::from(Errno::CHILD));
    let Ok(()) = check_lost(group, &[Call::Inspect, Call::Stop, Call::Reap]);
  }

  fn check_lost(mut group: Script, expected: &[Call]) -> Result<(), Never> {
    let mut phase = Phase::Running;

    for _ in 0..2 {
      let result = phase.poll().run(&mut group);
      assert_eq!(
        result.map_err(|fault| Errno::from_io_error(&fault)),
        Err(Some(Errno::CHILD))
      );
      assert_eq!(phase, Phase::Lost);
    }

    let Ok(()) = phase.cancel().run(&mut group);
    assert_eq!(group.calls.as_slice(), expected);
    Ok(())
  }

  #[test]
  fn cancellation_retries_a_transient_stop_only_once() {
    let Ok(mut group) = Script::new();
    group.stop_faults.extend([Errno::INTR, Errno::AGAIN]);
    let Ok(()) = Phase::Running.cancel().run(&mut group);
    assert_eq!(group.calls, [Call::Stop, Call::Stop, Call::Abandon]);
  }

  #[test]
  fn cancellation_does_not_retry_lost_or_denied_authority() {
    let Ok(mut lost) = Script::new();
    lost.stop_faults.push_back(Errno::CHILD);
    let Ok(()) = Phase::Running.cancel().run(&mut lost);
    assert_eq!(lost.calls, [Call::Stop]);
    let Ok(mut denied) = Script::new();
    denied.stop_faults.push_back(Errno::PERM);
    let Ok(()) = Phase::Running.cancel().run(&mut denied);
    assert_eq!(denied.calls, [Call::Stop, Call::Abandon]);
  }
}
