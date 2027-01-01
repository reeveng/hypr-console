//! An acknowledgement may be delayed past a restart or belong to an older transfer.

use super::*;
use console_core_state_machine_replay::exploration::{Counts, Limits, Model, Verdict, explore};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Transfer(u8);

impl Plan for Transfer {
  type Error = ();
  const SERVICES: &'static [Service] = &[Service::FileSystem];

  fn after_commit(&self) -> Result<Source, Never> {
    Ok(Source::Release)
  }
}

#[derive(Clone, Copy)]
enum Input {
  Restart,
  Answer(Reply<Transfer, ()>),
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
  LostReceipt,
  EarlyRelease,
  StaleReply,
}

type Machine = Handoff<Transfer>;

fn require<T: Eq>(actual: T, expected: T, failure: Failure) -> Result<(), Failure> {
  let Ok(fit) = Fit::between(&actual, &expected);

  match fit {
    Fit::Same => Ok(()),
    Fit::Different => Err(failure),
  }
}

impl Model for Transfer {
  type State = State<Transfer, ()>;
  type Action = Input;
  type Fault = Failure;

  fn initial(&self) -> Result<Self::State, Failure> {
    let Ok(start) = Machine::initialize(self, None);
    let expected = Action::Apply(Step::Commit(*self));
    require(
      (start.effect, start.state),
      (Some(expected), State::Pending(expected)),
      Failure::EarlyRelease,
    )?;
    Ok(start.state)
  }

  fn step(&self, before: &Self::State, input: &Input) -> Result<Self::State, Failure> {
    let reply = match input {
      Input::Restart => return self.restart(*before),
      Input::Answer(reply) => *reply,
    };
    let Ok(turn) = Machine::handle(*before, reply);

    let Ok(fit) = Fit::between(before, &State::Pending(reply.action));

    match fit {
      Fit::Same => self.check_reply(reply, turn),
      Fit::Different => {
        require(
          (turn.state, turn.effect),
          (*before, None),
          Failure::StaleReply,
        )?;
        Ok(turn.state)
      }
    }
  }
}

impl Transfer {
  fn check_reply(
    &self,
    reply: Reply<Self, ()>,
    turn: Turn<Self>,
  ) -> Result<State<Self, ()>, Failure> {
    match reply.action {
      Action::Apply(Step::Commit(_)) | Action::Inspect(Step::Commit(_)) => {
        self.check_commit(reply.outcome, &turn)?;
      }
      Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_)) => {}
    }

    Ok(turn.state)
  }

  fn check_commit(&self, outcome: Outcome<()>, turn: &Turn<Self>) -> Result<(), Failure> {
    let released = Action::Apply(Step::Release(*self));

    match outcome {
      Outcome::Confirmed => require(
        (turn.effect, turn.state),
        (Some(released), State::Pending(released)),
        Failure::EarlyRelease,
      ),
      Outcome::Refused(()) | Outcome::Unknown | Outcome::NotApplied => Self::unreleased(turn),
    }
  }

  fn unreleased(turn: &Turn<Self>) -> Result<(), Failure> {
    match turn.effect {
      Some(Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_))) => {
        return Err(Failure::EarlyRelease);
      }
      Some(Action::Apply(Step::Commit(_)) | Action::Inspect(Step::Commit(_))) | None => {}
    }

    match turn.state {
      State::Pending(Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_)))
      | State::Complete(_) => Err(Failure::EarlyRelease),
      State::Pending(Action::Apply(Step::Commit(_)) | Action::Inspect(Step::Commit(_)))
      | State::Refused(..)
      | State::MismatchedPlan => Ok(()),
    }
  }

  fn restart(&self, before: State<Self, ()>) -> Result<State<Self, ()>, Failure> {
    let Ok(turn) = Machine::initialize(self, Some(before));
    let expected = match before {
      State::Pending(Action::Apply(step) | Action::Inspect(step)) => Some(Action::Inspect(step)),
      State::Refused(..) | State::Complete(_) | State::MismatchedPlan => None,
    };
    require(turn.effect, expected, Failure::LostReceipt)?;
    Ok(turn.state)
  }
}

fn replies_for(step: Step<Transfer>) -> Result<impl Iterator<Item = Input>, Never> {
  let actions = [Action::Apply(step), Action::Inspect(step)];
  let outcomes = [
    Outcome::Confirmed,
    Outcome::NotApplied,
    Outcome::Unknown,
    Outcome::Refused(()),
  ];

  Ok(actions.into_iter().flat_map(move |action| {
    outcomes
      .into_iter()
      .map(move |outcome| Input::Answer(Reply { action, outcome }))
  }))
}

#[test]
fn every_pending_transfer_checks_its_receipt_and_only_confirmation_allows_release() {
  let mut inputs = alloc::vec![Input::Restart];

  for plan in [Transfer(1), Transfer(2)] {
    for step in [Step::Commit(plan), Step::Release(plan)] {
      let Ok(replies) = replies_for(step);
      inputs.extend(replies);
    }
  }

  let limits = Limits {
    states: 7,
    transitions: 231,
  };
  let Ok(found) = explore(&Transfer(1), &inputs, limits);
  assert!(matches!(
    found,
    Verdict::Proved(Counts {
      states: 7,
      transitions: 231
    })
  ));
}
