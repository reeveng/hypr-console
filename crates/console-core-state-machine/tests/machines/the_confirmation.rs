use console_core_state_machine::confirmed::{Confirmed, Outcome, Request, State};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::{EffectDependencies, Service, SingleEffectMachine};

#[derive(Debug, PartialEq, Eq)]
struct Set(u8);

impl EffectDependencies for Set {
  fn services(&self) -> Result<&'static [Service], console_core_state_machine::Never> {
    Ok(&[Service::Display])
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
    let Ok(unchanged) = Setting::apply_to(&mut state, offer(1, 3));
    assert_eq!(unchanged, None);
    let Ok(write) = Setting::apply_to(&mut state, offer(2, 4));
    assert_eq!(
      write,
      Some(Tagged {
        id: 2,
        value: Set(4)
      })
    );
    let applying = State::Applying {
      id: 2,
      previous: Some(3),
      proposed: 4,
    };
    assert_eq!(state, applying);
    let Ok(busy) = Setting::apply_to(&mut state, offer(3, 5));
    assert_eq!(busy, None);
    let Ok(stale) = Setting::apply_to(&mut state, Request::Finished { id: 1, outcome });
    assert_eq!(stale, None);
    assert_eq!(state, applying);
    let Ok(settled) = Setting::apply_to(&mut state, Request::Finished { id: 2, outcome });
    assert_eq!(settled, None);
    assert_eq!(state, expected);
    let late = Request::Finished {
      id: 2,
      outcome: Outcome::Uncertain,
    };
    let Ok(duplicate) = Setting::apply_to(&mut state, late);
    assert_eq!(duplicate, None);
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
    let Ok(ignored) = Setting::apply_to(&mut state, event);
    assert_eq!(ignored, None);
    assert_eq!(state, State::Invalidated(1));
  }

  let Ok(finished) = Setting::apply_to(&mut state, done(1));
  assert_eq!(finished, None);
  assert_eq!(state, State::Unknown);
  let Ok(retry) = Setting::apply_to(&mut state, offer(3));
  assert_eq!(
    retry,
    Some(Tagged {
      id: 3,
      value: Set(4)
    })
  );
}
