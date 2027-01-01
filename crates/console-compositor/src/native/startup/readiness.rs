//! The native login publishes its control address only after a workspace reply
//! and a final check for stop or child exit. A probe can block while either
//! descriptor becomes readable. Every attempt shares the same elapsed clock.
//!
//! The driver runs one effect to completion before delivering its reply. Each
//! attempt checks the descriptors, probes, then pauses or confirms readiness.
//! Stop and exit take priority at each wait. The deadline excludes equality.

use crate::native;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};
use console_operating_system::latch::Ready;
use std::cmp::Ordering;
use std::io;

const TIMEOUT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(100);
pub(super) const EFFECT_LIMIT: u32 = 100 * 3;

#[derive(Debug)]
pub(super) enum Readiness {
  Waiting(WaitFor),
  Probing,
  Finished(Outcome),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WaitFor {
  BeforeProbe,
  Retry,
  Confirmation,
}

#[derive(Debug)]
pub enum Outcome {
  Ready,
  Interrupted,
  ChildExited,
  Failed(StartupFault),
}

#[derive(Debug)]
pub enum StartupFault {
  TimedOut,
  WaitFailed(io::Error),
  ProbeFailed(native::Error),
}

pub(super) enum Observation {
  Waited(io::Result<Ready>, Duration),
  Probed(Result<(), native::Error>, Duration),
}

#[derive(Debug)]
pub(super) enum Work {
  Check,
  Probe,
  Pause(Duration, io::Error),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Check => &[Service::Clock, Service::Process, Service::Session],
      Self::Probe => &[Service::Clock, Service::Compositor],
      Self::Pause(..) => &[
        Service::Clock,
        Service::Process,
        Service::Session,
        Service::Diagnostics,
      ],
    })
  }
}

type Turn = SingleTransition<Readiness, Work>;

#[doc = "Owner = native compositor launcher"]
#[doc = "Lifetime = 1 startup timeout"]
#[doc = "Cost = 1 check, probe or pause per turn"]
#[doc = "Failure = Stop on child failure or timeout"]
#[doc = "Recovery = Retry only while startup time remains"]
#[doc = "Late events = Ignore replies outside the expected phase"]
#[doc = "Authorize Initialize by launcher -> Check"]
#[doc = "Authorize Probed by compositor probe -> Check, Pause"]
#[doc = "Authorize Waited by session guard -> Probe"]
impl SingleEffectMachine for Readiness {
  type Input = ();
  type State = Self;
  type Request = Observation;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn, Never> {
    Self::Waiting(WaitFor::BeforeProbe).request(Work::Check)
  }

  fn handle(state: Self, event: Observation) -> Result<Turn, Never> {
    match (state, event) {
      (Self::Probing, Observation::Probed(response, elapsed)) => Self::probed(response, elapsed),
      (Self::Waiting(reason), Observation::Waited(answer, elapsed)) => {
        reason.completed(answer, elapsed)
      }
      (unchanged @ Self::Finished(_), _)
      | (unchanged @ Self::Probing, Observation::Waited(..))
      | (unchanged @ Self::Waiting(_), Observation::Probed(..)) => Ok(Turn {
        state: unchanged,
        effect: None,
      }),
    }
  }
}

impl WaitFor {
  fn completed(self, answer: io::Result<Ready>, elapsed: Duration) -> Result<Turn, Never> {
    match answer {
      Err(fault) => Readiness::finish(Outcome::Failed(StartupFault::WaitFailed(fault))),
      Ok(Ready::Stopped) => Readiness::finish(Outcome::Interrupted),
      Ok(Ready::Readable) => Readiness::finish(Outcome::ChildExited),
      Ok(Ready::Elapsed) => self.elapsed(elapsed),
    }
  }

  fn elapsed(self, elapsed: Duration) -> Result<Turn, Never> {
    match (self, elapsed.cmp(&TIMEOUT)) {
      (Self::Retry, _) => Readiness::initialize(&(), None),
      (Self::BeforeProbe, Ordering::Less) => Readiness::Probing.request(Work::Probe),
      (Self::Confirmation, Ordering::Less) => Readiness::finish(Outcome::Ready),
      (Self::BeforeProbe | Self::Confirmation, Ordering::Equal | Ordering::Greater) => {
        Readiness::finish(Outcome::Failed(StartupFault::TimedOut))
      }
    }
  }
}

impl Readiness {
  fn probed(response: Result<(), native::Error>, elapsed: Duration) -> Result<Turn, Never> {
    match elapsed.cmp(&TIMEOUT) {
      Ordering::Equal | Ordering::Greater => {
        return Self::finish(Outcome::Failed(StartupFault::TimedOut));
      }
      Ordering::Less => {}
    }

    match response {
      Ok(()) => Self::Waiting(WaitFor::Confirmation).request(Work::Check),
      Err(native::Error::Io(fault)) => Self::socket_failed(fault, elapsed),
      Err(fault) => Self::finish(Outcome::Failed(StartupFault::ProbeFailed(fault))),
    }
  }

  fn socket_failed(fault: io::Error, elapsed: Duration) -> Result<Turn, Never> {
    match fault.kind() {
      io::ErrorKind::NotFound
      | io::ErrorKind::ConnectionRefused
      | io::ErrorKind::TimedOut
      | io::ErrorKind::WouldBlock => {
        let gap = TIMEOUT.within_limits_subtract(elapsed).min(RETRY);
        Self::Waiting(WaitFor::Retry).request(Work::Pause(gap, fault))
      }
      _ => Self::finish(Outcome::Failed(StartupFault::ProbeFailed(
        native::Error::Io(fault),
      ))),
    }
  }

  fn request(self, work: Work) -> Result<Turn, Never> {
    Ok(Turn {
      state: self,
      effect: Some(work),
    })
  }

  fn finish(outcome: Outcome) -> Result<Turn, Never> {
    Ok(Turn {
      state: Self::Finished(outcome),
      effect: None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Readiness::{Finished, Probing, Waiting};
  use WaitFor::{BeforeProbe, Confirmation, Retry};

  #[test]
  fn stop_exit_and_wait_failure_preempt_every_wait_even_at_the_deadline() {
    for reason in [BeforeProbe, Retry, Confirmation] {
      let wait =
        |answer| Readiness::handle(Waiting(reason), Observation::Waited(answer, TIMEOUT));
      let Ok(stopped) = wait(Ok(Ready::Stopped));
      let Ok(exited) = wait(Ok(Ready::Readable));
      let Ok(failed) = wait(Err(io::Error::from(io::ErrorKind::BrokenPipe)));

      assert!(matches!(stopped.state, Finished(Outcome::Interrupted)));
      assert!(matches!(exited.state, Finished(Outcome::ChildExited)));
      assert!(matches!(
        failed.state,
        Finished(Outcome::Failed(StartupFault::WaitFailed(_)))
      ));
      assert!(stopped.effect.is_none());
      assert!(exited.effect.is_none());
      assert!(failed.effect.is_none());
    }
  }

  #[test]
  fn only_transient_socket_errors_retry_and_the_last_pause_is_clipped() {
    for kind in [
      io::ErrorKind::NotFound,
      io::ErrorKind::ConnectionRefused,
      io::ErrorKind::TimedOut,
      io::ErrorKind::WouldBlock,
    ] {
      for (elapsed, gap) in [
        (Duration::ZERO, Duration::from_millis(100)),
        (Duration::from_millis(9999), Duration::from_millis(1)),
      ] {
        let response = Err(native::Error::Io(io::Error::from(kind)));
        let Ok(next) = Readiness::handle(Probing, Observation::Probed(response, elapsed));
        assert!(matches!(next.state, Waiting(Retry)));
        assert!(
          matches!(next.effect, Some(Work::Pause(delay, error)) if (delay, error.kind()) == (gap, kind))
        );
      }
    }

    for fault in [
      native::Error::InvalidReply,
      native::Error::Io(io::Error::from(io::ErrorKind::PermissionDenied)),
    ] {
      let Ok(next) = Readiness::handle(Probing, Observation::Probed(Err(fault), Duration::ZERO));
      assert!(matches!(
        next.state,
        Finished(Outcome::Failed(StartupFault::ProbeFailed(_)))
      ));
      assert!(next.effect.is_none());
    }
  }

  #[test]
  fn a_late_workspace_reply_cannot_publish_or_restart_the_session() {
    for elapsed in [TIMEOUT, Duration::from_secs(11)] {
      for state in [Waiting(BeforeProbe), Waiting(Confirmation)] {
        let Ok(next) = Readiness::handle(state, Observation::Waited(Ok(Ready::Elapsed), elapsed));
        assert!(matches!(
          next.state,
          Finished(Outcome::Failed(StartupFault::TimedOut))
        ));
        assert!(next.effect.is_none());
      }

      for response in [Ok(()), Err(native::Error::InvalidReply)] {
        let Ok(next) = Readiness::handle(Probing, Observation::Probed(response, elapsed));
        assert!(matches!(
          next.state,
          Finished(Outcome::Failed(StartupFault::TimedOut))
        ));
        assert!(next.effect.is_none());
      }
    }

    let Ok(late) = Readiness::handle(
      Finished(Outcome::Interrupted),
      Observation::Probed(Ok(()), Duration::ZERO),
    );
    assert!(matches!(late.state, Finished(Outcome::Interrupted)));
    assert!(late.effect.is_none());
  }
}
