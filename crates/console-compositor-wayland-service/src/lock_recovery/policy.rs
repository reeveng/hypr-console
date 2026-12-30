//! Supervise a recovery child until it claims the abandoned lock or is reaped.

use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use core::cmp::Ordering;

const CLAIM_PATIENCE: Duration = Duration::from_secs(5);
const RETRY_DELAY: Duration = Duration::from_secs(1);
const EXIT_GRACE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Need {
  Replacement,
  Claimed,
  Unneeded,
}

#[derive(Clone, Copy)]
pub(super) enum ChildStatus {
  Absent,
  Running,
  Exited,
  Unavailable,
}

pub(super) enum WaitFor {
  Claim,
  Exit,
}

#[derive(Default)]
pub(super) enum Worker<Process> {
  #[default]
  Idle,
  Launching {
    started: Duration,
  },
  Waiting {
    child: Process,
    deadline: Duration,
    waiting_for: WaitFor,
  },
  Serving(Process),
  Stopping {
    child: Process,
    signal_at: Duration,
  },
  WaitingToRetry {
    retry_at: Duration,
  },
}

pub(super) struct Observation {
  pub(super) now: Duration,
  pub(super) need: Need,
  pub(super) status: ChildStatus,
}

pub(super) enum Launch<Process> {
  Started(Process),
  Failed,
}

pub(super) enum Request<Process> {
  Observe(Observation),
  Launched(Launch<Process>),
}

pub(super) enum StopReason {
  ClaimExpired,
  LockAbandoned,
  Unobservable,
}

pub(super) enum Work<Process> {
  Launch,
  Revoke(Process),
  Stop(StopReason),
  Signal,
}

impl<Process> EffectDependencies for Work<Process> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Launch | Self::Stop(_) => &[Service::Process, Service::Display],
      Self::Revoke(_) => &[Service::Display, Service::Process],
      Self::Signal => &[Service::Process],
    })
  }
}

pub(super) struct Supervisor<Process>(core::marker::PhantomData<Process>);

#[doc = "Owner = lock recovery supervisor"]
#[doc = "Lifetime = 5 seconds to claim after launch"]
#[doc = "Cost = 1 child operation per observation"]
#[doc = "Failure = Keep the screen locked on launch failure"]
#[doc = "Recovery = Retry after the delay and revoke a retired child"]
#[doc = "Late events = Revoke a child reported outside launch"]
#[doc = "Authorize Initialize by compositor -> none"]
#[doc = "Authorize Launched by process driver -> Revoke"]
#[doc = "Authorize Observe by lock supervisor -> Launch, Revoke, Signal, Stop"]
impl<Process> SingleEffectMachine for Supervisor<Process> {
  type Input = ();
  type State = Worker<Process>;
  type Request = Request<Process>;
  type Effect = Work<Process>;

  fn initialize(
    _: &(),
    previous: Option<Worker<Process>>,
  ) -> Result<SingleTransition<Worker<Process>, Work<Process>>, Never> {
    let state = match previous {
      Some(worker) => worker,
      None => Worker::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    previous: Worker<Process>,
    request: Request<Process>,
  ) -> Result<SingleTransition<Worker<Process>, Work<Process>>, Never> {
    let (state, effect) = match (previous, request) {
      (worker, Request::Observe(observation)) => {
        let Ok(next) = worker.observe(observation);

        next
      }
      (Worker::Launching { started }, Request::Launched(Launch::Started(child))) => (
        Worker::Waiting {
          child,
          deadline: started.within_limits_add(CLAIM_PATIENCE),
          waiting_for: WaitFor::Claim,
        },
        None,
      ),
      (Worker::Launching { started }, Request::Launched(Launch::Failed)) => (
        Worker::WaitingToRetry {
          retry_at: started.within_limits_add(RETRY_DELAY),
        },
        None,
      ),
      (worker, Request::Launched(Launch::Started(child))) => (worker, Some(Work::Revoke(child))),
      (worker, Request::Launched(Launch::Failed)) => (worker, None),
    };

    Ok(SingleTransition { state, effect })
  }
}

impl<Process> Worker<Process> {
  pub(super) fn child(&self) -> Result<Option<&Process>, Never> {
    Ok(match self {
      Self::Waiting { child, .. } | Self::Serving(child) | Self::Stopping { child, .. } => {
        Some(child)
      }
      Self::Idle | Self::Launching { .. } | Self::WaitingToRetry { .. } => None,
    })
  }

  pub(super) fn child_mut(&mut self) -> Result<Option<&mut Process>, Never> {
    Ok(match self {
      Self::Waiting { child, .. } | Self::Serving(child) | Self::Stopping { child, .. } => {
        Some(child)
      }
      Self::Idle | Self::Launching { .. } | Self::WaitingToRetry { .. } => None,
    })
  }

  pub(super) fn wake_after(&self, now: Duration) -> Result<Option<Duration>, Never> {
    Ok(match self {
      Self::Waiting { deadline, .. } => Some(deadline.within_limits_subtract(now)),
      Self::WaitingToRetry { retry_at } => Some(retry_at.within_limits_subtract(now)),
      Self::Stopping { signal_at, .. } => Some(signal_at.within_limits_subtract(now)),
      Self::Idle | Self::Launching { .. } | Self::Serving(_) => None,
    })
  }

  fn observe(
    self,
    Observation { now, need, status }: Observation,
  ) -> Result<(Self, Option<Work<Process>>), Never> {
    let launch = (Self::Launching { started: now }, Some(Work::Launch));

    Ok(match (self, status) {
      (
        Self::Waiting { child, .. } | Self::Serving(child) | Self::Stopping { child, .. },
        ChildStatus::Exited,
      ) => (
        Self::WaitingToRetry {
          retry_at: now.within_limits_add(RETRY_DELAY),
        },
        Some(Work::Revoke(child)),
      ),
      (Self::Waiting { child, .. } | Self::Serving(child), ChildStatus::Unavailable) => {
        let Ok(stop) = Self::stop(child, now, StopReason::Unobservable);

        stop
      }
      (
        Self::Waiting {
          child,
          deadline,
          waiting_for,
        },
        ChildStatus::Running | ChildStatus::Absent,
      ) => match (need, now.cmp(&deadline)) {
        (Need::Claimed, _) => (Self::Serving(child), None),
        (Need::Replacement | Need::Unneeded, Ordering::Less) => (
          Self::Waiting {
            child,
            deadline,
            waiting_for,
          },
          None,
        ),
        (Need::Replacement | Need::Unneeded, Ordering::Equal | Ordering::Greater) => {
          let reason = match waiting_for {
            WaitFor::Claim => StopReason::ClaimExpired,
            WaitFor::Exit => StopReason::LockAbandoned,
          };
          let Ok(stop) = Self::stop(child, now, reason);

          stop
        }
      },
      (Self::Serving(child), ChildStatus::Running | ChildStatus::Absent) => match need {
        Need::Replacement => (
          Self::Waiting {
            child,
            deadline: now.within_limits_add(EXIT_GRACE),
            waiting_for: WaitFor::Exit,
          },
          None,
        ),
        Need::Claimed | Need::Unneeded => (Self::Serving(child), None),
      },
      (Self::Stopping { child, signal_at }, _) => match now.cmp(&signal_at) {
        Ordering::Less => (Self::Stopping { child, signal_at }, None),
        Ordering::Equal | Ordering::Greater => (
          Self::Stopping {
            child,
            signal_at: now.within_limits_add(RETRY_DELAY),
          },
          Some(Work::Signal),
        ),
      },
      (Self::WaitingToRetry { retry_at }, _) => match (need, now.cmp(&retry_at)) {
        (_, Ordering::Less) => (Self::WaitingToRetry { retry_at }, None),
        (Need::Replacement, Ordering::Equal | Ordering::Greater) => launch,
        (Need::Claimed | Need::Unneeded, Ordering::Equal | Ordering::Greater) => {
          (Self::Idle, None)
        }
      },
      (Self::Idle, _) => match need {
        Need::Replacement => launch,
        Need::Claimed | Need::Unneeded => (Self::Idle, None),
      },
      (waiting @ Self::Launching { .. }, _) => (waiting, None),
    })
  }

  fn stop(
    child: Process,
    now: Duration,
    reason: StopReason,
  ) -> Result<(Self, Option<Work<Process>>), Never> {
    Ok((
      Self::Stopping {
        child,
        signal_at: now.within_limits_add(RETRY_DELAY),
      },
      Some(Work::Stop(reason)),
    ))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unclaimed_child_is_revoked_before_another_is_launched() {
    let Ok(start) = Supervisor::handle(
      Worker::Idle,
      Request::Observe(Observation {
        now: Duration::ZERO,
        need: Need::Replacement,
        status: ChildStatus::Absent,
      }),
    );
    assert!(matches!(start.effect, Some(Work::Launch)));
    let Ok(spawned) = Supervisor::handle(start.state, Request::Launched(Launch::Started(1_u32)));
    assert_eq!(
      spawned.state.wake_after(Duration::ZERO),
      Ok(Some(CLAIM_PATIENCE))
    );

    let Ok(stopping) = Supervisor::handle(
      spawned.state,
      Request::Observe(Observation {
        now: CLAIM_PATIENCE,
        need: Need::Replacement,
        status: ChildStatus::Running,
      }),
    );
    assert!(matches!(
      stopping.effect,
      Some(Work::Stop(StopReason::ClaimExpired))
    ));
    assert_eq!(stopping.state.child(), Ok(Some(&1)));

    let Ok(reaped) = Supervisor::handle(
      stopping.state,
      Request::Observe(Observation {
        now: CLAIM_PATIENCE,
        need: Need::Replacement,
        status: ChildStatus::Exited,
      }),
    );
    assert!(matches!(reaped.effect, Some(Work::Revoke(1))));
    assert_eq!(
      reaped.state.wake_after(CLAIM_PATIENCE),
      Ok(Some(RETRY_DELAY))
    );

    let Ok(retry) = Supervisor::handle(
      reaped.state,
      Request::Observe(Observation {
        now: CLAIM_PATIENCE.within_limits_add(RETRY_DELAY),
        need: Need::Replacement,
        status: ChildStatus::Absent,
      }),
    );
    assert!(matches!(retry.effect, Some(Work::Launch)));
  }

  #[test]
  fn a_child_that_claimed_the_lock_can_wait_for_presentation() {
    let Ok(held) = Supervisor::handle(
      Worker::Waiting {
        child: 1_u32,
        deadline: CLAIM_PATIENCE,
        waiting_for: WaitFor::Claim,
      },
      Request::Observe(Observation {
        now: CLAIM_PATIENCE,
        need: Need::Claimed,
        status: ChildStatus::Running,
      }),
    );
    assert!(held.effect.is_none());
    assert!(matches!(held.state, Worker::Serving(1)));
    assert_eq!(held.state.wake_after(CLAIM_PATIENCE), Ok(None));
  }

  #[test]
  fn a_child_can_finish_its_protocol_roundtrip_after_releasing_the_lock() {
    let Ok(finishing) = Supervisor::handle(
      Worker::Serving(1_u32),
      Request::Observe(Observation {
        now: Duration::ZERO,
        need: Need::Replacement,
        status: ChildStatus::Running,
      }),
    );
    assert!(finishing.effect.is_none());
    assert_eq!(
      finishing.state.wake_after(Duration::ZERO),
      Ok(Some(EXIT_GRACE))
    );

    let Ok(stopping) = Supervisor::handle(
      finishing.state,
      Request::Observe(Observation {
        now: EXIT_GRACE,
        need: Need::Replacement,
        status: ChildStatus::Running,
      }),
    );
    assert!(matches!(
      stopping.effect,
      Some(Work::Stop(StopReason::LockAbandoned))
    ));
  }
}
