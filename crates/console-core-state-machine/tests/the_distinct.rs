use console_core_state_machine::distinct::{Changed, Distinct, Request};
use console_core_state_machine::{EffectDependencies, SingleEffectMachine};

#[test]
fn a_known_absence_suppresses_repeats_until_invalidated() {
  use Distinct::{Current, Unknown};
  use Request::{Invalidate, Observe};

  let empty = Current(None);
  let target = Current(Some(7));
  let changed = Some(Changed);
  let rows = [
    (
      Observe(None),
      [(empty, changed), (empty, None), (empty, changed)],
    ),
    (
      Observe(Some(7)),
      [(target, changed), (target, changed), (target, None)],
    ),
    (Invalidate, [(Unknown, None); 3]),
  ];

  for (request, expected) in rows {
    for (before, after) in [Unknown, empty, target].into_iter().zip(expected) {
      let Ok(turn) = Distinct::handle(before, request);
      assert_eq!((turn.state, turn.effect), after, "{before:?} {request:?}");
    }
  }

  assert_eq!(Changed.services(), Ok([].as_slice()));
}

#[test]
fn resuming_a_stream_preserves_the_last_key_without_cloning_it() {
  #[derive(Debug, PartialEq)]
  struct Fault(String);

  let message = || Fault(String::from("offline"));
  let observe = || Request::Observe(message());
  let Ok(mut first) = Distinct::initialize(&(), None);
  assert_eq!(first.state, Distinct::Unknown);
  assert_eq!(first.effect, None);
  assert_eq!(
    Distinct::apply_to(&mut first.state, observe()),
    Ok(Some(Changed))
  );
  let Ok(mut resumed) = Distinct::initialize(&(), Some(first.state));
  assert_eq!(resumed.effect, None);
  assert_eq!(resumed.state.changed(message()), Ok(None));
  assert_eq!(resumed.state.invalidate(), Ok(()));
  assert_eq!(resumed.state.changed(message()), Ok(Some(&message())));
  assert_eq!(resumed.state, Distinct::Current(message()));
}
