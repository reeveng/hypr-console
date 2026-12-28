use console_core_state_machine::batch::{Batch, Effect, Merge, Request};
use console_core_state_machine::{EffectDependencies, Never, SingleEffectMachine};
use core::cmp::Ordering;

#[derive(Debug, PartialEq, Eq)]
enum Change {
  Modified(String),
  Rescan,
}

impl Merge for Change {
  fn merge(self, later: Self) -> Result<Self, Never> {
    Ok(match (self, later) {
      (Self::Modified(first), Self::Modified(second)) => match first.cmp(&second) {
        Ordering::Equal => Self::Modified(first),
        Ordering::Less | Ordering::Greater => Self::Rescan,
      },
      (Self::Rescan, _) | (_, Self::Rescan) => Self::Rescan,
    })
  }
}

#[test]
fn repeated_notices_share_one_wake_and_distinct_paths_require_a_rescan() {
  let Ok(mut turn) = Batch::initialize(&(), None);
  assert_eq!(turn.state, Batch::Empty);
  assert_eq!(turn.effect, None);
  let modified = |path| Request::Push(Change::Modified(String::from(path)));
  let Ok(first) = Batch::apply_to(&mut turn.state, modified("a"));
  assert_eq!(first, Some(Effect::Schedule));
  assert_eq!(
    first.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(Batch::apply_to(&mut turn.state, modified("a")), Ok(None));
  assert_eq!(
    turn.state,
    Batch::Pending(Change::Modified(String::from("a")))
  );

  for path in ["b", "a"] {
    assert_eq!(Batch::apply_to(&mut turn.state, modified(path)), Ok(None));
    assert_eq!(turn.state, Batch::Pending(Change::Rescan));
  }

  let Ok(output) = Batch::apply_to(&mut turn.state, Request::Flush);
  assert_eq!(output, Some(Effect::Ready(Change::Rescan)));
  assert_eq!(
    output.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(turn.state, Batch::Empty);
  assert_eq!(Batch::apply_to(&mut turn.state, Request::Flush), Ok(None));
  assert_eq!(
    Batch::apply_to(&mut turn.state, modified("b")),
    Ok(Some(Effect::Schedule))
  );
}

#[test]
fn a_new_driver_reschedules_only_pending_batches() {
  let Ok(empty) = Batch::<()>::initialize(&(), Some(Batch::Empty));
  assert_eq!((empty.state, empty.effect), (Batch::Empty, None));
  let Ok(mut restored) = Batch::initialize(&(), Some(Batch::Pending(())));
  assert_eq!(restored.effect, Some(Effect::Schedule));
  assert_eq!(restored.state.observe(Request::Push(())), Ok(None));
  assert_eq!(
    restored.state.observe(Request::Flush),
    Ok(Some(Effect::Ready(())))
  );
  assert_eq!(restored.state, Batch::Empty);
}

#[test]
fn a_fixed_flush_boundary_starts_each_burst_empty() {
  let mut batch = Batch::Empty;

  for _ in 0..2 {
    assert_eq!(batch.flush(), Ok(None));
    let Ok(()) = batch.accumulate(());
    let Ok(()) = batch.accumulate(());
    assert_eq!(batch.flush(), Ok(Some(())));
  }
}
