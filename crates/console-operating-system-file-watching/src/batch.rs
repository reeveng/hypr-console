//! Coalesce pending notices for a single scope into one invalidation.

use crate::FileInvalidation;
use console_core_state_machine::batch::Batch;

pub type InvalidationBatch = Batch<FileInvalidation>;

#[cfg(test)]
mod tests {
  use super::*;
  use console_program_contract::FilePath;

  #[test]
  fn repeated_notices_keep_the_path_and_distinct_notices_require_a_rescan() {
    let at = FilePath::from("first");
    let mut batch = InvalidationBatch::default();
    let Ok(()) = batch.accumulate(FileInvalidation::Modified(at.clone()));
    let Ok(()) = batch.accumulate(FileInvalidation::Modified(at.clone()));
    assert_eq!(
      batch,
      Batch::Pending(FileInvalidation::Modified(at.clone()))
    );

    let Ok(()) = batch.accumulate(FileInvalidation::Modified(FilePath::from("second")));
    let Ok(()) = batch.accumulate(FileInvalidation::Modified(at.clone()));
    assert_eq!(batch.flush(), Ok(Some(FileInvalidation::Rescan)));
    assert_eq!(batch.flush(), Ok(None));

    let Ok(()) = batch.accumulate(FileInvalidation::Modified(at.clone()));
    assert_eq!(batch.flush(), Ok(Some(FileInvalidation::Modified(at))));
  }
}
