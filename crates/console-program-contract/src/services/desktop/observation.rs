//! A complete desktop at one commit. Storage and identifiers belong to the
//! provider. Neither the observation nor a cursor grants access to a window.

use console_core_effect::channel_schema::{Identity, Schema};
use console_core_never::Never;
use core::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Desktop<Windows, Workspaces, Outputs, Focus, Layers = ()> {
  pub windows: Windows,
  pub workspaces: Workspaces,
  pub outputs: Outputs,
  pub focus: Focus,
  pub layers: Layers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Observation<State> {
  pub version: Version,
  pub state: State,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Version {
  pub generation: u64,
  pub revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Cursor(Option<Version>);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
  Advanced,
  Obsolete,
}

impl Cursor {
  #[doc = "One cursor per authorized connection. A full snapshot can skip revisions."]
  #[doc = "Stale notifications do not make an older revision acceptable again."]
  pub fn accept(&mut self, next: Version) -> Result<Progress, Never> {
    let candidate = match (next.generation, next.revision) {
      (0, _) | (_, 0) => return Ok(Progress::Obsolete),
      valid => valid,
    };
    let current = self
      .0
      .map(|previous| (previous.generation, previous.revision));
    let Ok(order) = Identity::SCHEMA.compare(&Some(candidate), &current);
    Ok(match order {
      Ordering::Greater => {
        self.0 = Some(next);
        Progress::Advanced
      }
      Ordering::Less | Ordering::Equal => Progress::Obsolete,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn independent_readers_can_skip_updates_but_never_go_backwards() {
    let mut first = Cursor::default();
    let mut second = Cursor::default();
    let version = |generation, revision| Version {
      generation,
      revision,
    };
    assert_eq!(first.accept(version(1, 0)), Ok(Progress::Obsolete));
    assert_eq!(first.accept(version(1, 3)), Ok(Progress::Advanced));
    assert_eq!(first.accept(version(1, 3)), Ok(Progress::Obsolete));
    assert_eq!(second.accept(version(1, 1)), Ok(Progress::Advanced));
    assert_eq!(first.accept(version(2, 1)), Ok(Progress::Advanced));
    assert_eq!(first.accept(version(1, 9)), Ok(Progress::Obsolete));
    assert_eq!(second.accept(version(1, 9)), Ok(Progress::Advanced));
  }
}
