use console_core_state_machine::Fit;
use console_core_state_machine::batch::{Batch, Effect, Merge, Request};
use console_core_state_machine::{EffectDependencies, Never, SingleEffectMachine};

#[derive(Debug, PartialEq, Eq)]
enum Change {
  Modified(String),
  Rescan,
}

impl Merge for Change {
  fn merge(self, later: Self) -> Result<Self, Never> {
    Ok(match (self, later) {
      (Self::Modified(first), Self::Modified(second)) => {
        let Ok(fit) = Fit::between(&first, &second);

        match fit {
          Fit::Same => Self::Modified(first),
          Fit::Different => Self::Rescan,
        }
      }
      (Self::Rescan, Self::Modified(_) | Self::Rescan) | (Self::Modified(_), Self::Rescan) => {
        Self::Rescan
      }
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
  let Ok(duplicate) = Batch::apply_to(&mut turn.state, modified("a"));
  assert_eq!(duplicate, None);
  assert_eq!(
    turn.state,
    Batch::Pending(Change::Modified(String::from("a")))
  );

  for path in ["b", "a"] {
    let Ok(merged) = Batch::apply_to(&mut turn.state, modified(path));
    assert_eq!(merged, None);
    assert_eq!(turn.state, Batch::Pending(Change::Rescan));
  }

  let Ok(output) = Batch::apply_to(&mut turn.state, Request::Flush);
  assert_eq!(output, Some(Effect::Ready(Change::Rescan)));
  assert_eq!(
    output.as_ref().map(EffectDependencies::services),
    Some(Ok([].as_slice()))
  );
  assert_eq!(turn.state, Batch::Empty);
  let Ok(empty) = Batch::apply_to(&mut turn.state, Request::Flush);
  assert_eq!(empty, None);
  let Ok(scheduled) = Batch::apply_to(&mut turn.state, modified("b"));
  assert_eq!(scheduled, Some(Effect::Schedule));
}

#[test]
fn a_new_driver_reschedules_only_pending_batches() {
  let Ok(empty) = Batch::<()>::initialize(&(), Some(Batch::Empty));
  assert_eq!((empty.state, empty.effect), (Batch::Empty, None));
  let Ok(mut restored) = Batch::initialize(&(), Some(Batch::Pending(())));
  assert_eq!(restored.effect, Some(Effect::Schedule));
  let Ok(added) = restored.state.observe(Request::Push(()));
  assert_eq!(added, None);
  let Ok(flushed) = restored.state.observe(Request::Flush);
  assert_eq!(flushed, Some(Effect::Ready(())));
  assert_eq!(restored.state, Batch::Empty);
}

#[test]
fn a_fixed_flush_boundary_starts_each_burst_empty() {
  let mut batch = Batch::Empty;

  for _ in 0..2 {
    let Ok(before) = batch.flush();
    assert_eq!(before, None);
    let Ok(()) = batch.accumulate(());
    let Ok(()) = batch.accumulate(());
    let Ok(after) = batch.flush();
    assert_eq!(after, Some(()));
  }
}
