//! One machine per context. The first exit wins. Until the session finishes
//! a join or replacement the stopped context still owns its generation, so a
//! failed store operation can be retried with the same exit.

use super::{Exit, Fault, Lifetime};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
  Running(Lifetime),
  Stopped(Lifetime, Exit),
}

#[derive(Clone, Copy)]
pub(super) enum Request {
  End(Exit),
  Join,
  Restart,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  ClearDocuments,
  ReleaseGeneration(Exit),
  Replace,
  Refused(Fault),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ClearDocuments | Self::Refused(_) => &[],
      Self::ReleaseGeneration(_) => &[Service::Software],
      Self::Replace => &[Service::Software, Service::FileSystem],
    })
  }
}

impl Lifetime {
  fn restart(self) -> Result<Work, Never> {
    Ok(match self {
      Self::Bound => Work::Refused(Fault::NotSupervised),
      Self::Supervised => Work::Replace,
    })
  }
}

#[doc = "Owner = The program supervisor owns the process lifetime, documents and generation lease."]
#[doc = "Lifetime = 1 process from launch to exit and subsequent join or replacement"]
#[doc = "Cost = 1 lifecycle state and one work item per request"]
#[doc = "Failure = A running process refuses join and replacement."]
#[doc = "Recovery = Only a supervised stopped process can request replacement."]
#[doc = "Late events = Repeated exit reports are refused after the first exit."]
#[doc = "Authorize Initialize by launcher -> none"]
#[doc = "Authorize End by process monitor -> ClearDocuments, Refused"]
#[doc = "Authorize Join by process owner -> ReleaseGeneration, Refused"]
#[doc = "Authorize Restart by process supervisor -> Replace, Refused"]
impl SingleEffectMachine for Phase {
  type Input = Lifetime;
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    lifetime: &Lifetime,
    _: Option<Self>,
  ) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Running(*lifetime),
      effect: None,
    })
  }

  fn handle(mut state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    let work = match (state, request) {
      (Self::Running(lifetime), Request::End(exit)) => {
        state = Self::Stopped(lifetime, exit);
        Work::ClearDocuments
      }
      (Self::Running(_), Request::Join | Request::Restart) => Work::Refused(Fault::StillRunning),
      (Self::Stopped(..), Request::End(_)) => Work::Refused(Fault::Settled),
      (Self::Stopped(_, exit), Request::Join) => Work::ReleaseGeneration(exit),
      (Self::Stopped(lifetime, _), Request::Restart) => {
        let Ok(restart) = lifetime.restart();
        restart
      }
    };
    Ok(SingleTransition {
      state,
      effect: Some(work),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_first_exit_revokes_access_and_only_supervised_contexts_restart() -> Result<(), Never>
  {
    for lifetime in [Lifetime::Bound, Lifetime::Supervised] {
      let running = Phase::Running(lifetime);
      let stopped = Phase::Stopped(lifetime, Exit::Failed);
      let restart = match lifetime {
        Lifetime::Bound => Work::Refused(Fault::NotSupervised),
        Lifetime::Supervised => Work::Replace,
      };

      for (start, request, next, work) in [
        (
          running,
          Request::Join,
          running,
          Work::Refused(Fault::StillRunning),
        ),
        (
          running,
          Request::Restart,
          running,
          Work::Refused(Fault::StillRunning),
        ),
        (
          running,
          Request::End(Exit::Failed),
          stopped,
          Work::ClearDocuments,
        ),
        (
          stopped,
          Request::End(Exit::Cancelled),
          stopped,
          Work::Refused(Fault::Settled),
        ),
        (
          stopped,
          Request::Join,
          stopped,
          Work::ReleaseGeneration(Exit::Failed),
        ),
        (stopped, Request::Restart, stopped, restart),
      ] {
        let Ok(turn) = Phase::handle(start, request);
        assert_eq!(turn.state, next);
        assert_eq!(turn.effect, Some(work));
      }
    }

    Ok(())
  }
}
