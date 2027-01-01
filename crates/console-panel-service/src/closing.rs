//! The lifetime pipe belongs to one panel worker. Only a ready pipe authorizes
//! joining its worker and running its finalizer. A zero budget still allows
//! one immediate probe, including after an interruption consumed the budget.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_core_time::{Duration, DurationArithmetic};

use super::{DrawingError, Progress, Wake, drawing_ended};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Finish {
  Spare,
  Presented,
  Unpresented(DrawingError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
  Finalize(Progress),
  Abandon(Option<Progress>),
}

impl Finish {
  pub(super) fn expired(self) -> Result<Decision, Never> {
    Ok(Decision::Abandon(match self {
      Self::Spare | Self::Presented => None,
      Self::Unpresented(_) => Some(Progress::Failed),
    }))
  }

  fn stopped(self) -> Result<Decision, Never> {
    let Ok(progress) = match self {
      Self::Spare | Self::Presented => Ok(Progress::Gone),
      Self::Unpresented(fault) => drawing_ended(fault),
    };
    Ok(Decision::Finalize(progress))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Budget {
  pub finished: Finish,
  pub patience: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
  Measuring(Budget),
  Waiting(Budget, Duration),
  Ended(Decision),
}

pub(super) enum Request {
  Elapsed(Duration),
  Woke(Wake),
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Measure,
  Wait(Duration),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Measure => &[Service::Clock],
      Self::Wait(_) => &[Service::Channels, Service::Clock],
    })
  }
}

type Turn = SingleTransition<Closing, Work>;

#[doc = "Owner = Panel service"]
#[doc = "Lifetime = 1 attempt to close a panel worker"]
#[doc = "Cost = 1 lifetime descriptor and a bounded wait"]
#[doc = "Failure = Exhausting the deadline or a wait error abandons the worker."]
#[doc = "Recovery = Only a ready descriptor authorizes joining the worker and running its finalizer."]
#[doc = "Late events = Ended ignores all clock and descriptor replies."]
#[doc = "Authorize Initialize by panel service -> Measure"]
#[doc = "Authorize Elapsed by monotonic clock -> Wait"]
#[doc = "Authorize Woke by lifetime descriptor -> Measure"]
#[doc = "Authorize Failed by polling service -> none"]
impl SingleEffectMachine for Closing {
  type State = Self;
  type Input = Budget;
  type Request = Request;
  type Effect = Work;

  fn initialize(input: &Budget, _: Option<Self>) -> Result<Turn, Never> {
    input.measure()
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    match (state, request) {
      (Self::Measuring(budget), Request::Elapsed(elapsed)) => budget.wait(elapsed),
      (Self::Waiting(budget, remaining), Request::Woke(wake)) => budget.woke(remaining, wake),
      (Self::Waiting(budget, _), Request::Failed) => budget.timeout(),
      (Self::Ended(_), _)
      | (Self::Measuring(_), Request::Woke(_) | Request::Failed)
      | (Self::Waiting(..), Request::Elapsed(_)) => Ok(Turn {
        state,
        effect: None,
      }),
    }
  }
}

impl Budget {
  fn measure(self) -> Result<Turn, Never> {
    Ok(Turn {
      state: Closing::Measuring(self),
      effect: Some(Work::Measure),
    })
  }

  fn wait(self, elapsed: Duration) -> Result<Turn, Never> {
    let remaining = self.patience.within_limits_subtract(elapsed);
    Ok(Turn {
      state: Closing::Waiting(self, remaining),
      effect: Some(Work::Wait(remaining)),
    })
  }

  fn woke(self, remaining: Duration, wake: Wake) -> Result<Turn, Never> {
    match wake {
      Wake::Ready => {
        let Ok(decision) = self.finished.stopped();
        Ok(Turn {
          state: Closing::Ended(decision),
          effect: None,
        })
      }
      Wake::TimedOut => self.timeout(),
      Wake::Interrupted => match remaining {
        Duration::ZERO => self.timeout(),
        _positive => self.measure(),
      },
    }
  }

  fn timeout(self) -> Result<Turn, Never> {
    let Ok(decision) = self.finished.expired();
    Ok(Turn {
      state: Closing::Ended(decision),
      effect: None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const BUDGET: Budget = Budget {
    finished: Finish::Presented,
    patience: Duration::from_secs(2),
  };

  #[test]
  fn interrupted_waits_keep_the_original_budget_and_probe_once_at_zero() {
    let Ok(start) = Closing::initialize(&BUDGET, None);
    let mut state = start.state;
    assert_eq!(start.effect, Some(Work::Measure));

    for (elapsed, remaining) in [(0, 2), (1, 1)] {
      assert_eq!(
        state.observe(Request::Elapsed(Duration::from_secs(elapsed))),
        Ok(Some(Work::Wait(Duration::from_secs(remaining))))
      );
      assert_eq!(
        state.observe(Request::Woke(Wake::Interrupted)),
        Ok(Some(Work::Measure))
      );
    }

    assert_eq!(
      state.observe(Request::Elapsed(BUDGET.patience)),
      Ok(Some(Work::Wait(Duration::ZERO)))
    );
    assert_eq!(state.observe(Request::Woke(Wake::Interrupted)), Ok(None));
    let abandoned = Closing::Ended(Decision::Abandon(None));
    assert_eq!(state, abandoned);
    assert_eq!(state.observe(Request::Woke(Wake::Ready)), Ok(None));
    assert_eq!(state, abandoned);
  }

  #[test]
  fn only_the_stopped_worker_can_finalize_even_after_drawing_was_cancelled() {
    for (finished, progress, expired) in [
      (Finish::Spare, Progress::Gone, None),
      (Finish::Presented, Progress::Gone, None),
      (
        Finish::Unpresented(DrawingError::Cancelled),
        Progress::Gone,
        Some(Progress::Failed),
      ),
      (
        Finish::Unpresented(DrawingError::Unavailable),
        Progress::Failed,
        Some(Progress::Failed),
      ),
    ] {
      let waiting = Closing::Waiting(Budget { finished, ..BUDGET }, Duration::ZERO);

      for (request, expected) in [
        (Request::Woke(Wake::Ready), Decision::Finalize(progress)),
        (Request::Woke(Wake::TimedOut), Decision::Abandon(expired)),
        (Request::Failed, Decision::Abandon(expired)),
      ] {
        let Ok(turn) = Closing::handle(waiting, request);
        assert_eq!(turn.state, Closing::Ended(expected));
        assert_eq!(turn.effect, None);
      }
    }
  }
}
