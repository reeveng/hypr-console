//! Run with `cargo kani -p console-kernel-paravirtual-devices --lib --harness block::proofs`.

use super::*;

#[kani::proof]
#[kani::unwind(6)]
fn success_requires_two_distinct_completions_after_submission() {
  let sectors = Sectors {
    first: kani::any(),
    second: kani::any(),
  };
  let Ok(start) = Batch::initialize(&sectors, None);
  let Some(Read(queued)) = start.effect else {
    panic!("the initial read effect is required");
  };
  assert_eq!(queued.first, sectors.first);
  assert_eq!(queued.second, sectors.second);

  let mut state = start.state;
  enum Expected {
    Submitting,
    WaitingForBoth,
    WaitingForFirst,
    WaitingForSecond,
    Complete,
    Failed(Fault),
  }
  let mut expected = Expected::Submitting;

  for _ in 0..5 {
    let request = match kani::any::<u8>() % 6 {
      0 => Request::Submitted,
      1 => Request::Received(Slot::First),
      2 => Request::Received(Slot::Second),
      3 => Request::Failed(Fault::Completion),
      4 => Request::Failed(Fault::Device),
      _ => Request::Failed(Fault::Timeout),
    };

    expected = match (expected, &request) {
      (Expected::Submitting, Request::Submitted) => Expected::WaitingForBoth,
      (Expected::WaitingForBoth, Request::Received(Slot::First)) => Expected::WaitingForSecond,
      (Expected::WaitingForBoth, Request::Received(Slot::Second)) => Expected::WaitingForFirst,
      (Expected::WaitingForFirst, Request::Received(Slot::First))
      | (Expected::WaitingForSecond, Request::Received(Slot::Second)) => Expected::Complete,
      (terminal @ (Expected::Complete | Expected::Failed(_)), _) => terminal,
      (_, Request::Failed(fault)) => Expected::Failed(*fault),
      (unchanged, _) => unchanged,
    };

    let Ok(result) = Batch::handle(state, request);
    state = result.state;
    assert!(result.effect.is_none());
    assert_eq!(
      state,
      match expected {
        Expected::Submitting => State::Submitting,
        Expected::WaitingForBoth => State::Reading(Completions::Waiting),
        Expected::WaitingForFirst => State::Reading(Completions::Second),
        Expected::WaitingForSecond => State::Reading(Completions::First),
        Expected::Complete => State::Complete,
        Expected::Failed(fault) => State::Failed(fault),
      },
    );
  }

  kani::cover!(state == State::Complete);
  kani::cover!(state == State::Failed(Fault::Timeout));
}
