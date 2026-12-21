//! One acquisition, with all four body outcomes and both cleanup outcomes.

use super::{Cause, Defect, Exit, acquire_release};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
  New,
  Acquired,
  Used,
  Released,
}

fn body_outcome(exit: &Exit<(), u8>) -> u8 {
  match exit {
    Exit::Success(()) => 0,
    Exit::Failure(Cause::Fail(2)) => 1,
    Exit::Failure(Cause::Interrupt) => 2,
    Exit::Failure(Cause::Die(Defect::ClosedScope)) => 3,
    _ => 4,
  }
}

#[kani::proof]
#[kani::unwind(2)]
fn release_obligation() {
  let acquired: bool = kani::any();
  let cleanup_fails: bool = kani::any();
  let outcome = kani::any::<u8>() % 4;
  let token: u8 = kani::any();
  let mut phase = Phase::New;
  let Ok(resource) = acquire_release(
    |phase: &mut Phase| {
      assert!(*phase == Phase::New);
      if acquired {
        *phase = Phase::Acquired;
        Ok(token)
      } else {
        Err(1u8)
      }
    },
    |phase: &mut Phase, value: u8, exit: &Exit<(), u8>| {
      assert!(*phase == Phase::Used);
      assert_eq!(token, value);
      assert_eq!(body_outcome(exit), outcome);
      *phase = Phase::Released;
      if cleanup_fails { Err(3) } else { Ok(()) }
    },
  );
  let ended = resource.scoped_with_context(&mut phase, |stage, value| {
    assert!(*stage == Phase::Acquired);
    assert_eq!(token, *value);
    *stage = Phase::Used;
    match outcome {
      0 => Exit::Success(()),
      1 => Exit::Failure(Cause::Fail(2)),
      2 => Exit::Failure(Cause::Interrupt),
      _ => Exit::Failure(Cause::Die(Defect::ClosedScope)),
    }
  });

  if !acquired {
    assert!(phase == Phase::New);
    assert!(matches!(ended, Exit::Failure(Cause::Fail(1))));
    return;
  }
  assert!(phase == Phase::Released);
  if !cleanup_fails {
    assert_eq!(body_outcome(&ended), outcome);
  } else if outcome == 0 {
    assert!(matches!(ended, Exit::Failure(Cause::Fail(3))));
  } else {
    let Exit::Failure(Cause::Sequential(first, second)) = ended else {
      panic!("both failures must survive");
    };
    assert_eq!(body_outcome(&Exit::Failure(*first)), outcome);
    assert!(matches!(*second, Cause::Fail(3)));
  }
}
