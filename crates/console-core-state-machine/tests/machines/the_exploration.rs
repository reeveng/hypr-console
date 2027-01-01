#![cfg(feature = "alloc")]

use console_core_state_machine::exploration::{
  Counts, Exhausted, Limits, Model, Unknown, Verdict, explore, replay, sample,
};
use console_core_state_machine::refresh::{
  Activity, Effect, Policy, Publish, ReadId, Refresh, Request, State,
};
use console_core_state_machine::{Fit, MultiEffectMachine, Service};

const READ: ReadId = ReadId(1);

const ACTIONS: [Request<u8>; 4] = [
  Request::Refresh(READ),
  Request::Completed(READ, 7),
  Request::Rejected(READ),
  Request::Stop,
];
const LIMITS: Limits = Limits {
  states: 4,
  transitions: 16,
};

#[derive(Debug, Clone, Copy)]
enum Implementation {
  Production,
  PublishAfterStop,
  DuplicateRead,
  DropPublication,
}

#[derive(Debug, PartialEq, Eq)]
enum Violation {
  UnexpectedRead,
  Shutdown,
  WrongPublication,
}

impl Model for Implementation {
  type State = State;
  type Action = Request<u8>;
  type Fault = Violation;

  fn initial(&self) -> Result<State, Violation> {
    let policy = Policy {
      publish: Publish::Each,
      reading: &[Service::FileSystem],
      publishing: &[Service::Display],
    };
    let Ok(start) = Refresh::<u8>::initial_transition(&policy, None);

    match start.effects.as_slice() {
      [] => Ok(start.state),
      [_, ..] => Err(Violation::UnexpectedRead),
    }
  }

  fn step(&self, before: &State, action: &Request<u8>) -> Result<State, Violation> {
    let Ok(previous) = before.activity();
    let Ok(mut next) = Refresh::transition(*before, action.clone());
    let Ok(activity) = next.state.activity();

    match self {
      Self::Production => {}
      Self::PublishAfterStop => match (previous, action) {
        (Activity::Stopped, Request::Completed(_, value)) => next
          .effects
          .push(Effect::Publish(&[Service::Display], *value)),
        (Activity::Stopped, Request::Refresh(_) | Request::Rejected(_) | Request::Stop)
        | (
          Activity::Idle | Activity::InFlight,
          Request::Refresh(_) | Request::Completed(..) | Request::Rejected(_) | Request::Stop,
        ) => {}
      },
      Self::DuplicateRead => match (previous, action) {
        (Activity::Idle, Request::Refresh(id)) => {
          next.effects.push(Effect::Read(*id, &[Service::FileSystem]))
        }
        (Activity::Idle, Request::Completed(..) | Request::Rejected(_) | Request::Stop)
        | (
          Activity::Stopped | Activity::InFlight,
          Request::Refresh(_) | Request::Completed(..) | Request::Rejected(_) | Request::Stop,
        ) => {}
      },
      Self::DropPublication => match (previous, action) {
        (Activity::InFlight, Request::Completed(..)) => next.effects.clear(),
        (Activity::InFlight, Request::Refresh(_) | Request::Rejected(_) | Request::Stop)
        | (
          Activity::Idle | Activity::Stopped,
          Request::Refresh(_) | Request::Completed(..) | Request::Rejected(_) | Request::Stop,
        ) => {}
      },
    }

    check_effects(previous, action, activity, &next.effects)?;
    Ok(next.state)
  }
}

fn check_effects(
  previous: Activity,
  action: &Request<u8>,
  activity: Activity,
  effects: &[Effect<u8>],
) -> Result<(), Violation> {
  match (previous, action) {
    (
      Activity::Stopped,
      Request::Refresh(_) | Request::Completed(..) | Request::Rejected(_) | Request::Stop,
    )
    | (Activity::Idle | Activity::InFlight, Request::Stop) => require(
      (activity, effects),
      (Activity::Stopped, &[]),
      Violation::Shutdown,
    ),
    (Activity::Idle, Request::Refresh(id)) => require(
      (activity, effects),
      (
        Activity::InFlight,
        &[Effect::Read(*id, &[Service::FileSystem])],
      ),
      Violation::UnexpectedRead,
    ),
    (Activity::InFlight, Request::Completed(_, value)) => publication(*value, activity, effects),
    (Activity::Idle, Request::Completed(..))
    | (Activity::Idle | Activity::InFlight, Request::Rejected(_))
    | (Activity::InFlight, Request::Refresh(_)) => {
      require(effects, &[], Violation::UnexpectedRead)
    }
  }
}

fn require<T: Eq, E>(actual: T, expected: T, fault: E) -> Result<(), E> {
  let Ok(fit) = Fit::between(&actual, &expected);

  match fit {
    Fit::Same => Ok(()),
    Fit::Different => Err(fault),
  }
}

fn publication(value: u8, activity: Activity, effects: &[Effect<u8>]) -> Result<(), Violation> {
  let published = Effect::Publish(&[Service::Display], value);

  match activity {
    Activity::InFlight => require(
      effects,
      &[published, Effect::Read(READ, &[Service::FileSystem])],
      Violation::WrongPublication,
    ),
    Activity::Idle => require(effects, &[published], Violation::WrongPublication),
    Activity::Stopped => Err(Violation::WrongPublication),
  }
}

#[test]
fn every_reachable_refresh_transition_is_checked_including_self_loops() {
  let model = Implementation::Production;
  let Ok(proof) = explore(&model, &ACTIONS, LIMITS);
  assert!(matches!(
    proof,
    Verdict::Proved(Counts {
      states: 4,
      transitions: 16
    })
  ));
  let Ok(short) = explore(
    &model,
    &ACTIONS,
    Limits {
      states: 3,
      ..LIMITS
    },
  );
  assert!(matches!(short, Verdict::Bounded(_, Exhausted::States)));
  let Ok(shorter) = explore(
    &model,
    &ACTIONS,
    Limits {
      transitions: 15,
      ..LIMITS
    },
  );
  assert!(matches!(
    shorter,
    Verdict::Bounded(_, Exhausted::Transitions)
  ));
  let Ok(empty) = explore(&model, &[], LIMITS);
  assert!(matches!(empty, Verdict::Unknown(Unknown::NoActions)));
}

#[test]
fn a_mutated_transition_has_a_shortest_replayable_counterexample() {
  let model = Implementation::PublishAfterStop;
  let Ok(found) = explore(&model, &ACTIONS, LIMITS);
  assert!(
    matches!(&found, Verdict::Violated { trace, fault: Violation::Shutdown }
    if matches!(trace.as_slice(), [Request::Stop, Request::Completed(READ, 7)]))
  );
  let noisy = [
    Request::Refresh(READ),
    Request::Stop,
    Request::Rejected(READ),
    Request::Completed(READ, 7),
  ];
  let Ok(reduced) = sample(&model, [noisy.as_slice()], 12);
  assert_eq!(reduced, found);
  assert_eq!(
    replay(&model, &[Request::Stop, Request::Completed(READ, 7)]),
    Err(Violation::Shutdown)
  );
  let Ok(original) = sample(&model, [noisy.as_slice()], 0);
  assert_eq!(
    original,
    Verdict::Violated {
      trace: noisy.to_vec(),
      fault: Violation::Shutdown
    }
  );
  let Ok(clean) = sample(&Implementation::Production, [noisy.as_slice()], 12);
  assert!(matches!(clean, Verdict::Sampled(1)));
  let Ok(empty) = sample(&model, [], 12);
  assert!(matches!(empty, Verdict::Unknown(Unknown::NoSamples)));
}

#[test]
fn generated_histories_preserve_setup_and_bound_the_number_of_trials() {
  use console_core_state_machine::exploration::{Cases, generate};

  let cases = Cases {
    depth: 2,
    samples: 20,
    replays: 10,
  };
  let production = Implementation::Production;
  assert_eq!(
    generate(&production, &[], &ACTIONS, cases),
    Ok(Verdict::Sampled(16))
  );
  assert_eq!(
    generate(
      &production,
      &[],
      &ACTIONS,
      Cases {
        samples: 3,
        ..cases
      }
    ),
    Ok(Verdict::Sampled(3))
  );
  assert_eq!(
    generate(&production, &[], &[], cases),
    Ok(Verdict::Unknown(Unknown::NoActions))
  );
  assert_eq!(
    generate(
      &production,
      &[],
      &ACTIONS,
      Cases {
        samples: 0,
        ..cases
      }
    ),
    Ok(Verdict::Unknown(Unknown::NoSamples))
  );
  assert_eq!(
    generate(&production, &[], &[], Cases { depth: 0, ..cases }),
    Ok(Verdict::Sampled(1))
  );
  let setup = [Request::Rejected(READ), Request::Stop];
  assert_eq!(
    generate(&Implementation::PublishAfterStop, &setup, &ACTIONS, cases),
    Ok(Verdict::Violated {
      trace: vec![
        Request::Rejected(READ),
        Request::Stop,
        Request::Completed(READ, 7)
      ],
      fault: Violation::Shutdown,
    })
  );
}

#[test]
fn shrinking_payloads_keeps_the_same_fault_and_shares_the_deletion_budget() {
  use console_core_state_machine::exploration::sample_with;

  let model = Implementation::PublishAfterStop;
  let trace = [Request::Stop, Request::Completed(READ, 255)];
  let smaller = |_: &Request<u8>| [Request::Rejected(READ), Request::Completed(READ, 0)];
  let Ok(original) = sample_with(&model, [trace.as_slice()], 2, smaller);
  assert_eq!(
    original,
    Verdict::Violated {
      trace: trace.to_vec(),
      fault: Violation::Shutdown
    }
  );
  let Ok(reduced) = sample_with(&model, [trace.as_slice()], 6, smaller);
  assert_eq!(
    reduced,
    Verdict::Violated {
      trace: vec![Request::Stop, Request::Completed(READ, 0)],
      fault: Violation::Shutdown
    }
  );
}

#[test]
fn reductions_preserve_the_first_failure_when_a_different_one_follows() {
  use console_core_state_machine::Observation;
  use console_core_state_machine::exploration::{Contract, sample_with};

  let model = Contract::<Refresh<u8>, _> {
    input: &Policy {
      publish: Publish::Each,
      reading: &[],
      publishing: &[],
    },
    check: |turn: Observation<'_, Refresh<u8>>| match turn {
      Observation::Handled {
        request: Request::Refresh(_),
        ..
      } => Err(Violation::UnexpectedRead),
      Observation::Handled {
        request: Request::Completed(..),
        ..
      } => Err(Violation::WrongPublication),
      Observation::Initialized { .. }
      | Observation::Handled {
        request: Request::Stop | Request::Rejected(_),
        ..
      } => Ok(()),
    },
  };
  let trace = [Request::Completed(READ, 7), Request::Refresh(READ)];
  let smaller = |_: &Request<u8>| {
    [
      Request::Stop,
      Request::Refresh(READ),
      Request::Completed(READ, 0),
    ]
  };
  let Ok(found) = sample_with(&model, [trace.as_slice()], 6, smaller);
  assert_eq!(
    found,
    Verdict::Violated {
      trace: vec![Request::Completed(READ, 0)],
      fault: Violation::WrongPublication,
    }
  );
}

#[derive(Debug, PartialEq, Eq)]
enum DetectionError {
  Survived,
  Incomplete,
  WrongFault,
  ReplayMismatch,
  ProductionFailed(Violation),
}

fn detect(mutation: Implementation, expected: Violation) -> Result<(), DetectionError> {
  let Ok(result) = explore(&mutation, &ACTIONS, LIMITS);
  let (trace, fault) = match result {
    Verdict::Violated { trace, fault } => (trace, fault),
    Verdict::Proved(_) => return Err(DetectionError::Survived),
    Verdict::Bounded(..) | Verdict::Unknown(_) | Verdict::Sampled(_) => {
      return Err(DetectionError::Incomplete);
    }
  };
  require(&fault, &expected, DetectionError::WrongFault)?;
  require(
    replay(&mutation, &trace),
    Err(expected),
    DetectionError::ReplayMismatch,
  )?;
  replay(&Implementation::Production, &trace)
    .map(|_| ())
    .map_err(DetectionError::ProductionFailed)
}

#[test]
fn detects_publication_after_shutdown() -> Result<(), DetectionError> {
  detect(Implementation::PublishAfterStop, Violation::Shutdown)
}

#[test]
fn detects_a_duplicate_read() -> Result<(), DetectionError> {
  detect(Implementation::DuplicateRead, Violation::UnexpectedRead)
}

#[test]
fn detects_a_missing_publication() -> Result<(), DetectionError> {
  detect(Implementation::DropPublication, Violation::WrongPublication)
}
