//! Latest supplies one coalesced view per worker turn. The worker finishes
//! each save and its acknowledgement before it takes another view.

use super::{Capture, Outcome};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;

#[derive(Default)]
pub(super) enum Published<T> {
  #[default]
  Empty,
  Writing(u64),
  Fresh(Capture<T>, Outcome),
  Checked(Capture<T>),
  Verifying(u64),
}

pub(super) enum Request<T> {
  Offer(Capture<T>),
  Saved(Capture<T>, Outcome),
  Prepare(u64),
  Accepted(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Work<T> {
  Persist(Capture<T>),
  Reply(Outcome),
}

impl<T> EffectDependencies for Work<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Persist(_) => &[Service::Session],
      Self::Reply(_) => &[Service::Channels],
    })
  }
}

type Turn<T> = SingleTransition<Published<T>, Work<T>>;

#[doc = "Owner = The window writer owns one snapshot or its outstanding save."]
#[doc = "Lifetime = 1 worker drained after the queue closes"]
#[doc = "Cost = 1 write per offer and at most one recheck per preparation"]
#[doc = "Failure = An observed failure permits a retry on the next preparation."]
#[doc = "Recovery = A new writer starts empty and verifies through the session provider."]
#[doc = "Late events = Only a matching save or accepted reply advances its revision."]
#[doc = "Authorize Initialize by writer -> none"]
#[doc = "Authorize Offer by window -> Persist"]
#[doc = "Authorize Prepare by listener -> Persist, Reply"]
#[doc = "Authorize Saved by session provider -> Reply"]
#[doc = "Authorize Accepted by waiter -> none"]
impl<T> SingleEffectMachine for Published<T> {
  type Input = ();
  type State = Self;
  type Request = Request<T>;
  type Effect = Work<T>;

  fn initialize(_: &(), _: Option<Self>) -> Result<Turn<T>, Never> {
    Ok(Turn {
      state: Self::Empty,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request<T>) -> Result<Turn<T>, Never> {
    match request {
      Request::Offer(view) => state.offer(view),
      Request::Saved(view, outcome) => state.saved(view, outcome),
      Request::Prepare(revision) => state.prepare(revision),
      Request::Accepted(revision) => state.accepted(revision),
    }
  }
}

impl<T> Published<T> {
  fn quiet(self) -> Result<Turn<T>, Never> {
    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn reply(self, outcome: Outcome) -> Result<Turn<T>, Never> {
    Ok(Turn {
      state: self,
      effect: Some(Work::Reply(outcome)),
    })
  }

  fn offer(self, view: Capture<T>) -> Result<Turn<T>, Never> {
    match &self {
      Self::Writing(_) | Self::Verifying(_) => return self.quiet(),
      Self::Fresh(old, _) | Self::Checked(old) => match view.revision.cmp(&old.revision) {
        Ordering::Less | Ordering::Equal => return self.quiet(),
        Ordering::Greater => {}
      },
      Self::Empty => {}
    }

    Ok(Turn {
      state: Self::Writing(view.revision),
      effect: Some(Work::Persist(view)),
    })
  }

  fn saved(self, view: Capture<T>, outcome: Outcome) -> Result<Turn<T>, Never> {
    match self {
      Self::Writing(id) => {
        let Ok(relation) = Identity::SCHEMA.equivalent(&id, &view.revision);

        match relation {
          Equivalence::Equal => Self::Fresh(view, outcome).quiet(),
          Equivalence::Different => self.quiet(),
        }
      }
      Self::Verifying(id) => {
        let Ok(relation) = Identity::SCHEMA.equivalent(&id, &view.revision);

        match relation {
          Equivalence::Equal => Self::Checked(view).reply(outcome),
          Equivalence::Different => self.quiet(),
        }
      }
      Self::Empty | Self::Fresh(..) | Self::Checked(_) => self.quiet(),
    }
  }

  fn accepted(self, revision: u64) -> Result<Turn<T>, Never> {
    match self {
      Self::Fresh(view, outcome) => {
        let Ok(relation) = Identity::SCHEMA.equivalent(&view.revision, &revision);

        match relation {
          Equivalence::Equal => Self::Checked(view).quiet(),
          Equivalence::Different => Self::Fresh(view, outcome).quiet(),
        }
      }
      Self::Empty | Self::Writing(_) | Self::Verifying(_) | Self::Checked(_) => self.quiet(),
    }
  }

  fn prepare(self, revision: u64) -> Result<Turn<T>, Never> {
    match self {
      Self::Empty => match revision {
        0 => self.reply(Outcome::Current),
        1.. => self.reply(Outcome::AtRisk),
      },
      Self::Fresh(ref view, outcome) => {
        let Ok(confirmation) = view.confirmation(revision, outcome);
        self.reply(confirmation)
      }
      Self::Checked(view) => match view.revision.cmp(&revision) {
        Ordering::Less => Self::Checked(view).reply(Outcome::AtRisk),
        Ordering::Equal | Ordering::Greater => Ok(Turn {
          state: Self::Verifying(view.revision),
          effect: Some(Work::Persist(view)),
        }),
      },
      Self::Writing(_) | Self::Verifying(_) => self.reply(Outcome::AtRisk),
    }
  }
}

impl<T> Capture<T> {
  fn confirmation(&self, revision: u64, outcome: Outcome) -> Result<Outcome, Never> {
    Ok(match self.revision.cmp(&revision) {
      Ordering::Less => Outcome::AtRisk,
      Ordering::Greater => outcome,
      Ordering::Equal => match outcome {
        Outcome::Current => Outcome::Committed(revision),
        Outcome::Ephemeral | Outcome::Committed(_) | Outcome::AtRisk => outcome,
      },
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn late_saves_and_unrelated_acknowledgements_leave_the_current_offer_intact() {
    let capture = |revision| Capture {
      revision,
      value: Some(()),
    };
    let mut state = Published::Empty;
    let Ok(start) = Published::apply_to(&mut state, Request::Offer(capture(8)));
    assert!(matches!(
      start,
      Some(Work::Persist(Capture { revision: 8, .. }))
    ));
    let Ok(late) = Published::apply_to(&mut state, Request::Saved(capture(7), Outcome::Current));
    assert_eq!(late, None);
    assert!(matches!(state, Published::Writing(8)));
    let Ok(saved) = Published::apply_to(&mut state, Request::Saved(capture(8), Outcome::Current));
    assert_eq!(saved, None);
    let Ok(stale) = Published::apply_to(&mut state, Request::Offer(capture(6)));
    assert_eq!(stale, None);
    let Ok(ignored) = Published::apply_to(&mut state, Request::Accepted(7));
    assert_eq!(ignored, None);
    let Ok(reply) = Published::apply_to(&mut state, Request::Prepare(8));
    assert!(matches!(reply, Some(Work::Reply(Outcome::Committed(8)))));
  }
}
