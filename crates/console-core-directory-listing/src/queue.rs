//! Breadth-first work for a bounded directory walk. Reserve a slot when
//! enqueuing a folder so a wide directory cannot grow the queue past the
//! remaining budget. The driver decides which children may be opened.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use std::collections::VecDeque;
use std::path::PathBuf;

pub struct FolderQueue {
  pending: VecDeque<PathBuf>,
  available: u32,
  issued: u32,
}

impl FolderQueue {
  pub fn new(roots: impl IntoIterator<Item = PathBuf>, limit: u32) -> Result<Self, Never> {
    let mut queue = Self {
      pending: VecDeque::new(),
      available: limit,
      issued: 0,
    };

    for root in roots {
      match queue.available {
        0 => break,
        1.. => {
          let Ok(()) = queue.enqueue(root);
        }
      }
    }

    Ok(queue)
  }

  pub fn enqueue(&mut self, folder: PathBuf) -> Result<(), Never> {
    match self.available {
      0 => Ok(()),
      1.. => {
        self.pending.push_back(folder);
        self.available = self.available.within_limits_subtract(1);
        Ok(())
      }
    }
  }

  pub fn issued(&self) -> Result<u32, Never> {
    Ok(self.issued)
  }

  pub fn next_folder(&mut self) -> Result<Option<PathBuf>, Never> {
    Ok(match self.pending.pop_front() {
      Some(folder) => {
        self.issued = self.issued.within_limits_add(1);
        Some(folder)
      }
      None => None,
    })
  }

  pub fn batch(&mut self, size: u32) -> Result<Vec<PathBuf>, Never> {
    let mut folders = Vec::new();

    for _ in 0..size {
      let Ok(next) = self.next_folder();

      match next {
        Some(folder) => folders.push(folder),
        None => break,
      }
    }

    Ok(folders)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn single_and_batched_reads_spend_the_same_budget_in_discovery_order() {
    let Ok(mut queue) = FolderQueue::new(["a", "b"].map(PathBuf::from), 3);
    assert_eq!(queue.next_folder(), Ok(Some(PathBuf::from("a"))));
    let Ok(()) = queue.enqueue(PathBuf::from("a/child"));
    let Ok(()) = queue.enqueue(PathBuf::from("a/extra"));
    assert_eq!(
      queue.batch(10),
      Ok(vec![PathBuf::from("b"), PathBuf::from("a/child")])
    );
    assert_eq!(queue.issued(), Ok(3));
    let Ok(()) = queue.enqueue(PathBuf::from("b/late"));
    assert_eq!(queue.next_folder(), Ok(None));
    assert_eq!(queue.issued(), Ok(3));
  }
}
