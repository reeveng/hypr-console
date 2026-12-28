//! An acknowledgement may be delayed past a restart or belong to an older transfer.

use super::*;
use crate::exploration::{Counts, Limits, Model, Verdict, explore};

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

impl Model for Transfer {
  type State = State<Transfer, ()>;
  type Action = Input;
  type Fault = Failure;

  fn initial(&self) -> Result<Self::State, Failure> {
    let Ok(start) = Machine::initialize(self, None);
    let expected = Action::Apply(Step::Commit(*self));
    ((start.effect, start.state) == (Some(expected), State::Pending(expected)))
      .then_some(start.state)
      .ok_or(Failure::EarlyRelease)
  }

  fn step(&self, before: &Self::State, input: &Input) -> Result<Self::State, Failure> {
    let reply = match input {
      Input::Restart => return self.restart(*before),
      Input::Answer(reply) => *reply,
    };
    let Ok(turn) = Machine::handle(*before, reply);

    match ReplyFit::from(*before == State::Pending(reply.action)) {
      ReplyFit::ThisStep => self.check_reply(reply, turn),
      ReplyFit::AnotherStep => ((turn.state, turn.effect) == (*before, None))
        .then_some(turn.state)
        .ok_or(Failure::StaleReply),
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
      Outcome::Confirmed => ((turn.effect, turn.state)
        == (Some(released), State::Pending(released)))
        .then_some(())
        .ok_or(Failure::EarlyRelease),
      Outcome::Refused(()) | Outcome::Unknown | Outcome::NotApplied => Self::unreleased(turn),
    }
  }

  fn unreleased(turn: &Turn<Self>) -> Result<(), Failure> {
    let committed = matches!(
      (turn.effect, turn.state),
      (
        Some(Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_))),
        _
      ) | (
        _,
        State::Pending(Action::Apply(Step::Release(_)) | Action::Inspect(Step::Release(_)))
      ) | (_, State::Complete(_))
    );
    (!committed).then_some(()).ok_or(Failure::EarlyRelease)
  }

  fn restart(&self, before: State<Self, ()>) -> Result<State<Self, ()>, Failure> {
    let Ok(turn) = Machine::initialize(self, Some(before));
    let expected = match before {
      State::Pending(Action::Apply(step) | Action::Inspect(step)) => Some(Action::Inspect(step)),
      State::Refused(..) | State::Complete(_) | State::MismatchedPlan => None,
    };
    (turn.effect == expected)
      .then_some(turn.state)
      .ok_or(Failure::LostReceipt)
  }
}

#[test]
fn every_pending_transfer_checks_its_receipt_and_only_confirmation_allows_release() {
  let mut inputs = alloc::vec![Input::Restart];

  for plan in [Transfer(1), Transfer(2)] {
    for step in [Step::Commit(plan), Step::Release(plan)] {
      for action in [Action::Apply(step), Action::Inspect(step)] {
        for outcome in [
          Outcome::Confirmed,
          Outcome::NotApplied,
          Outcome::Unknown,
          Outcome::Refused(()),
        ] {
          inputs.push(Input::Answer(Reply { action, outcome }));
        }
      }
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
