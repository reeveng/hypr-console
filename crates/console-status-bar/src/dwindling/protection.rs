use super::{Action, Charge, Levels, alert};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
  #[default]
  Idle,
  Starting(Action, u32),
  Running(Action),
}

pub(super) enum Request {
  Reading(Charge, Levels, Option<u32>, Completion),
  Started,
  Failed,
}

pub(super) enum Completion {
  Pending,
  Ended,
  EmergencySucceeded,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work {
  Start(Action),
  Remember(u32),
}

pub(super) struct Protection;

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Work::Start(_) => &[Service::Process],
      Work::Remember(_) => &[Service::FileSystem],
    })
  }
}

impl SingleEffectMachine for Protection {
  type Input = ();
  type State = State;
  type Request = Request;
  type Effect = Work;

  fn initialize(
    _: &Self::Input,
    _previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    Ok(SingleTransition {
      state: State::Idle,
      effect: None,
    })
  }

  fn handle(
    state: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, Self::Effect>, Never> {
    let (updated, effect) = match (state, request) {
      (State::Starting(action, number), Request::Started) => {
        let remember = match action {
          Action::Emergency => None,
          Action::Configured(_) => Some(Work::Remember(number)),
        };
        (State::Running(action), remember)
      }
      (State::Starting(..), Request::Failed) => (State::Idle, None),
      (State::Idle | State::Running(_), Request::Reading(reading, levels, read, completion)) => {
        let (after_completion, told) = match (state, completion) {
          (State::Running(Action::Emergency), Completion::EmergencySucceeded) => {
            (State::Idle, Some(Action::Emergency))
          }
          (previous, outcome) => {
            let next_state = match outcome {
              Completion::Pending => previous,
              Completion::Ended | Completion::EmergencySucceeded => State::Idle,
            };
            let told = match read {
              Some(number) => Action::of_number(number)?,
              None => None,
            };
            (next_state, told)
          }
        };
        decide(after_completion, reading, levels, told, read)?
      }
      _ => (state, None),
    };
    Ok(SingleTransition {
      state: updated,
      effect,
    })
  }
}

fn decide(
  state: State,
  reading: Charge,
  levels: Levels,
  told: Option<Action>,
  read: Option<u32>,
) -> Result<(State, Option<Work>), Never> {
  let charge = match reading.percent {
    Some(charge) => charge,
    None => return Ok((state, None)),
  };
  let decision = alert(levels, charge, reading.filling, told)?;
  let number = match decision.told {
    Some(action) => action.number()?,
    None => 0,
  };
  Ok(match (decision.act, state) {
    (Some(action), State::Idle) => (State::Starting(action, number), Some(Work::Start(action))),
    (None, _) => (
      state,
      (read != Some(number)).then_some(Work::Remember(number)),
    ),
    (Some(_), State::Running(_) | State::Starting(..)) => (state, None),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn emergency_is_only_remembered_after_a_successful_exit() {
    let Ok(charge) = Charge::of("1 unplugged Discharging");
    let reading = |done| Request::Reading(charge, Levels::default(), None, done);
    let Ok(first) = Protection::handle(State::Idle, reading(Completion::Ended));
    assert_eq!(first.effect, Some(Work::Start(Action::Emergency)));
    let Ok(started) = Protection::handle(first.state, Request::Started);
    assert_eq!(started.effect, None);
    let Ok(busy) = Protection::handle(started.state, reading(Completion::Pending));
    assert_eq!(busy.effect, None);
    let Ok(retry) = Protection::handle(busy.state, reading(Completion::Ended));
    assert_eq!(retry.effect, first.effect);
    let Ok(success) = Protection::handle(busy.state, reading(Completion::EmergencySucceeded));
    let Ok(number) = Action::Emergency.number();
    assert_eq!(success.effect, Some(Work::Remember(number)));
  }
}
