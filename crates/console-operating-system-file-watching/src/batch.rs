//! Coalesce pending notices for a single scope into one invalidation.

use core::cmp::Ordering;

use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};

use crate::FileInvalidation;

pub struct InvalidationBatch;

impl SingleEffectMachine for InvalidationBatch {
  type Input = ();
  type State = Option<FileInvalidation>;
  type Request = FileInvalidation;
  type Effect = Never;

  fn initialize(
    _: &(),
    previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, Never>, Never> {
    let state = match previous {
      Some(pending) => pending,
      None => None,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    current: Self::State,
    notice: FileInvalidation,
  ) -> Result<SingleTransition<Self::State, Never>, Never> {
    let pending = match (current, notice) {
      (Some(FileInvalidation::Rescan), _) | (_, FileInvalidation::Rescan) => {
        FileInvalidation::Rescan
      }
      (None, changed @ FileInvalidation::Modified(_)) => changed,
      (Some(FileInvalidation::Modified(earlier)), FileInvalidation::Modified(at)) => {
        match earlier.cmp(&at) {
          Ordering::Equal => FileInvalidation::Modified(at),
          Ordering::Less | Ordering::Greater => FileInvalidation::Rescan,
        }
      }
    };

    Ok(SingleTransition {
      state: Some(pending),
      effect: None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_program_contract::FilePath;

  #[test]
  fn repeated_notices_keep_the_path_and_distinct_notices_require_a_rescan() {
    let at = FilePath::from("first");
    let Ok(initial) = InvalidationBatch::initialize(&(), None);
    let Ok(first) =
      InvalidationBatch::handle(initial.state, FileInvalidation::Modified(at.clone()));
    let Ok(repeat) =
      InvalidationBatch::handle(first.state, FileInvalidation::Modified(at.clone()));
    assert_eq!(repeat.state, Some(FileInvalidation::Modified(at.clone())));

    let Ok(distinct) = InvalidationBatch::handle(
      repeat.state,
      FileInvalidation::Modified(FilePath::from("second")),
    );
    assert_eq!(distinct.state, Some(FileInvalidation::Rescan));

    let Ok(pending) = InvalidationBatch::handle(distinct.state, FileInvalidation::Modified(at));
    assert_eq!(pending.state, Some(FileInvalidation::Rescan));
  }
}
