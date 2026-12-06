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
  let mut submitted = false;
  let mut first = false;
  let mut second = false;
  let mut failed = None;

  for _ in 0..5 {
    let request = match kani::any::<u8>() % 6 {
      0 => Request::Submitted,
      1 => Request::Received(Slot::First),
      2 => Request::Received(Slot::Second),
      3 => Request::Failed(Fault::Completion),
      4 => Request::Failed(Fault::Device),
      _ => Request::Failed(Fault::Timeout),
    };

    match (failed, first && second, &request) {
      (None, false, Request::Submitted) => submitted = true,
      (None, false, Request::Received(Slot::First)) => first |= submitted,
      (None, false, Request::Received(Slot::Second)) => second |= submitted,
      (None, false, Request::Failed(fault)) => failed = Some(*fault),
      _ => {}
    }

    let Ok(result) = Batch::handle(state, request);
    state = result.state;
    assert!(result.effect.is_none());
    assert_eq!(state == State::Complete, first && second);
    assert_eq!(
      failed,
      match state {
        State::Failed(fault) => Some(fault),
        _ => None,
      },
    );
  }

  kani::cover!(state == State::Complete);
  kani::cover!(state == State::Failed(Fault::Timeout));
}
