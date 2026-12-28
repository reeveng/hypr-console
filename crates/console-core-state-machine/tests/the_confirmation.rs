use console_core_state_machine::confirmed::{Confirmed, Outcome, Request, State};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{SingleEffectMachine, effect_services};

#[derive(Debug, PartialEq, Eq)]
struct Set(u8);

effect_services! {
  Set {
    Self(_) => [Display],
  }
}

type Setting = Confirmed<u32, u8, Set>;

#[test]
fn only_a_matching_success_advances_the_baseline() {
  let offer = |id, key| Request::Offer {
    key,
    work: Tagged {
      id,
      value: Set(key),
    },
  };

  for (outcome, expected) in [
    (Outcome::Applied, State::Current(4)),
    (Outcome::Rejected, State::Current(3)),
    (Outcome::Uncertain, State::Unknown),
  ] {
    let mut state = State::Current(3);
    assert_eq!(Setting::apply_to(&mut state, offer(1, 3)), Ok(None));
    assert_eq!(
      Setting::apply_to(&mut state, offer(2, 4)),
      Ok(Some(Tagged {
        id: 2,
        value: Set(4)
      }))
    );
    let applying = State::Applying {
      id: 2,
      previous: Some(3),
      proposed: 4,
    };
    assert_eq!(state, applying);
    assert_eq!(Setting::apply_to(&mut state, offer(3, 5)), Ok(None));
    assert_eq!(
      Setting::apply_to(&mut state, Request::Finished { id: 1, outcome }),
      Ok(None)
    );
    assert_eq!(state, applying);
    assert_eq!(
      Setting::apply_to(&mut state, Request::Finished { id: 2, outcome }),
      Ok(None)
    );
    assert_eq!(state, expected);
    let late = Request::Finished {
      id: 2,
      outcome: Outcome::Uncertain,
    };
    assert_eq!(Setting::apply_to(&mut state, late), Ok(None));
    assert_eq!(state, expected);
  }
}

#[test]
fn invalidation_waits_for_the_writer_but_discards_its_confirmation() {
  let offer = |id| Request::Offer {
    key: 4,
    work: Tagged { id, value: Set(4) },
  };
  let Ok(initial) = Setting::initialize(&(), Some(State::Current(4)));
  assert_eq!(initial.state, State::Unknown);
  let Ok(started) = Setting::handle(initial.state, offer(1));
  assert_eq!(
    started.effect,
    Some(Tagged {
      id: 1,
      value: Set(4)
    })
  );
  let mut state = started.state;
  let done = |id| Request::Finished {
    id,
    outcome: Outcome::Applied,
  };

  for event in [Request::Invalidate, Request::Invalidate, offer(2), done(2)] {
    assert_eq!(Setting::apply_to(&mut state, event), Ok(None));
    assert_eq!(state, State::Invalidated(1));
  }

  assert_eq!(Setting::apply_to(&mut state, done(1)), Ok(None));
  assert_eq!(state, State::Unknown);
  assert_eq!(
    Setting::apply_to(&mut state, offer(3)),
    Ok(Some(Tagged {
      id: 3,
      value: Set(4)
    }))
  );
}
