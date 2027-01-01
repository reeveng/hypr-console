use console_core_state_machine::identity::Tagged;
use console_core_state_machine::join::{Join, Joined, Request};
use console_core_state_machine::{EffectDependencies, SingleEffectMachine};

#[test]
fn each_side_wins_once_and_only_for_the_current_operation() {
  use Join::{Closed, HaveLeft, HaveRight, Waiting};
  use Request::{Cancel, Left, Right};

  let waiting = (Waiting(1), None);
  let have_left = |value| (HaveLeft(Tagged { id: 1, value }), None);
  let have_right = |value| (HaveRight(Tagged { id: 1, value }), None);
  let done = (Closed, None);
  let unchanged = [waiting, have_left(7), have_right('a'), done];
  let joined = |left, right| {
    (
      Closed,
      Some(Tagged {
        id: 1,
        value: Joined { left, right },
      }),
    )
  };
  let rows = [
    (
      1,
      Left(8),
      [have_left(8), have_left(7), joined(8, 'a'), done],
    ),
    (
      1,
      Right('b'),
      [have_right('b'), joined(7, 'b'), have_right('a'), done],
    ),
    (1, Cancel, [done; 4]),
    (2, Left(8), unchanged),
    (2, Right('b'), unchanged),
    (2, Cancel, unchanged),
  ];

  for (id, value, expected) in rows {
    for ((before, _), after) in unchanged.into_iter().zip(expected) {
      let Ok(turn) = Join::handle(before, Tagged { id, value });
      assert_eq!(
        (turn.state, turn.effect),
        after,
        "{before:?} {id} {value:?}"
      );
    }
  }
}

#[test]
fn a_new_attempt_cannot_pair_with_a_saved_or_late_result() {
  #[derive(Debug, PartialEq)]
  struct Number(u16);

  let previous = Join::HaveLeft(Tagged {
    id: 1,
    value: Number(7),
  });
  let Ok(mut turn) = Join::initialize(&2, Some(previous));
  assert_eq!(turn.state, Join::Waiting(2));
  assert_eq!(turn.effect, None);
  let ready = || Tagged {
    id: 2,
    value: Request::Right(()),
  };
  let Ok(waiting) = Join::apply_to(&mut turn.state, ready());
  assert_eq!(waiting, None);
  let number = |id, n| Tagged {
    id,
    value: Request::Left(Number(n)),
  };
  let Ok(stale) = Join::apply_to(&mut turn.state, number(1, 7));
  assert_eq!(stale, None);
  let Ok(result) = Join::apply_to(&mut turn.state, number(2, 8));
  assert_eq!(
    result,
    Some(Tagged {
      id: 2,
      value: Joined {
        left: Number(8),
        right: ()
      }
    })
  );
  assert_eq!(
    result.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(turn.state, Join::Closed);
  let Ok(duplicate) = Join::apply_to(&mut turn.state, ready());
  assert_eq!(duplicate, None);
}
