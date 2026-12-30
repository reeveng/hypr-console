//! Dispatch one battery command at a time. A configured alert counts once
//! its process starts. An emergency counts only on successful exit, so a
//! canceled or failed attempt can be retried on the next critical reading.
//! The driver reports startup synchronously and polls the child with each sample.

use crate::{Action, Alert, Charge, Levels, alert};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Watch {
  #[default]
  Idle,
  Starting(Action),
  Running(Action),
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
  Reading(Charge, Levels, Option<u32>, Completion),
  Started,
  Failed,
}

#[derive(Clone, Copy, Debug)]
pub enum Completion {
  Pending,
  Ended,
  Succeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
  Start(Action),
  Remember(u32),
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Start(_) => &[Service::Process],
      Work::Remember(_) => &[Service::FileSystem],
    })
  }
}

#[doc = "Owner = battery watcher"]
#[doc = "Lifetime = 1 alert until completion"]
#[doc = "Cost = 1 start or saved alert per turn"]
#[doc = "Failure = Return to idle on a failed launch"]
#[doc = "Recovery = Reevaluate on the next reading"]
#[doc = "Late events = Only a starting alert accepts launch status"]
#[doc = "Authorize Initialize by power service -> none"]
#[doc = "Authorize Failed by action driver -> none"]
#[doc = "Authorize Reading by charge monitor -> Start"]
#[doc = "Authorize Started by action driver -> Remember"]
impl SingleEffectMachine for Watch {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Work;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Work>, Never> {
    Ok(SingleTransition {
      state: Self::Idle,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, Work>, Never> {
    use Request::{Failed, Reading, Started};
    use Watch::{Idle, Running, Starting};

    let (next, effect) = match (state, request) {
      (Starting(action @ Action::Configured(_)), Started) => {
        let Ok(number) = action.number();

        (Running(action), Some(Work::Remember(number)))
      }
      (Starting(Action::Emergency), Started) => (Running(Action::Emergency), None),
      (Starting(_), Failed) => (Idle, None),
      (Idle | Running(_), Reading(reading, levels, read, completion)) => {
        let Ok(turn) = state.sample(reading, levels, read, completion);
        turn
      }
      (Starting(_), Reading(..)) | (Idle | Running(_), Started | Failed) => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl Watch {
  fn sample(
    self,
    reading: Charge,
    levels: Levels,
    read: Option<u32>,
    completion: Completion,
  ) -> Result<(Self, Option<Work>), Never> {
    let Ok((state, told)) = self.completed(completion, read);
    let charge = match reading.percent {
      Some(charge) => charge,
      None => return Ok((state, None)),
    };
    let Ok(decision) = alert(levels, charge, reading.filling, told);

    state.dispatch(decision, read)
  }

  fn completed(
    self,
    completion: Completion,
    read: Option<u32>,
  ) -> Result<(Self, Option<Action>), Never> {
    let told = match read {
      Some(number) => {
        let Ok(action) = Action::of_number(number);
        action
      }
      None => None,
    };

    Ok(match (self, completion) {
      (Self::Running(Action::Emergency), Completion::Succeeded) => {
        (Self::Idle, Some(Action::Emergency))
      }
      (_, Completion::Pending) => (self, told),
      (_, Completion::Ended | Completion::Succeeded) => (Self::Idle, told),
    })
  }

  fn dispatch(self, decision: Alert, read: Option<u32>) -> Result<(Self, Option<Work>), Never> {
    Ok(match (decision.act, self) {
      (Some(action), Self::Idle) => (Self::Starting(action), Some(Work::Start(action))),
      (Some(_), Self::Running(_) | Self::Starting(_)) => (self, None),
      (None, _) => {
        let number = match decision.told {
          Some(action) => {
            let Ok(saved) = action.number();
            saved
          }
          None => 0,
        };

        (
          self,
          (read != Some(number)).then_some(Work::Remember(number)),
        )
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Filling, Step};
  use Action::{Configured, Emergency};
  use Completion::{Ended, Pending, Succeeded};
  use Request::{Failed, Reading, Started};
  use Watch::{Idle, Running, Starting};
  use Work::{Remember, Start};

  #[test]
  fn every_dispatch_phase_handles_startup_and_exit_reports() {
    let low = Configured(Step::Low);
    let Ok(one) = Charge::of("1 unplugged Discharging");
    let Ok(plugged) = Charge::of("1 plugged Not charging");
    let sample = |charge, completion| Reading(charge, Levels::default(), Some(1), completion);
    let states = [
      Idle,
      Starting(low),
      Starting(Emergency),
      Running(low),
      Running(Emergency),
    ];
    let unchanged = states.map(|state| (state, None));
    let idle = (Idle, None);
    let starting = (Starting(low), None);
    let critical = (Starting(Emergency), None);
    let running = (Running(low), None);
    let busy = (Running(Emergency), None);
    let retry = (Starting(Emergency), Some(Start(Emergency)));
    let clear = (Idle, Some(Remember(0)));

    let rows = [
      (
        Started,
        [idle, (Running(low), Some(Remember(1))), busy, running, busy],
      ),
      (Failed, [idle, idle, idle, running, busy]),
      (
        sample(one, Pending),
        [retry, starting, critical, running, busy],
      ),
      (
        sample(one, Ended),
        [retry, starting, critical, retry, retry],
      ),
      (
        sample(one, Succeeded),
        [retry, starting, critical, retry, (Idle, Some(Remember(4)))],
      ),
      (
        sample(plugged, Succeeded),
        [clear, starting, critical, clear, clear],
      ),
      (sample(Charge::default(), Pending), unchanged),
      (
        sample(Charge::default(), Ended),
        [idle, starting, critical, idle, idle],
      ),
    ];

    for (request, expected) in rows {
      for (state, (next, effect)) in states.into_iter().zip(expected) {
        let Ok(turn) = Watch::handle(state, request);
        assert_eq!(
          (turn.state, turn.effect),
          (next, effect),
          "{state:?} {request:?}"
        );
      }
    }
  }

  #[test]
  fn a_failed_launch_retries_and_an_acknowledged_alert_waits_for_the_margin() {
    let mut watch = Idle;
    let low = Configured(Step::Low);
    let sample = |percent, read| {
      let reading = Charge {
        percent: Some(percent),
        filling: Filling::No,
      };
      Reading(reading, Levels::default(), read, Ended)
    };

    for (request, next, effect) in [
      (sample(25, None), Starting(low), Some(Start(low))),
      (Failed, Idle, None),
      (sample(24, None), Starting(low), Some(Start(low))),
      (Started, Running(low), Some(Remember(1))),
      (sample(27, Some(1)), Idle, None),
      (sample(25, Some(1)), Idle, None),
      (sample(28, Some(1)), Idle, Some(Remember(0))),
      (sample(25, Some(0)), Starting(low), Some(Start(low))),
    ] {
      let Ok(work) = watch.observe(request);
      assert_eq!((watch, work), (next, effect), "{request:?}");
    }
  }
}
