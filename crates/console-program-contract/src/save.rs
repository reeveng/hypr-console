//! The save machine owns the local head. A commit names the base version and
//! the operation. A lost reply is resolved from the receipt before a second
//! commit. Restoring a saved head keeps it when the caller still names the
//! same file, including when that caller last observed an older head. A
//! refusal leaves the head and keeps the unsaved edit.

use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_state_machine::identity::Operation;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

use crate::replication::{File, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edit {
  pub operation: Operation,
  pub base: Version,
  pub revision: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
  Stale,
  Full,
  Denied,
  Mismatch,
  Unrecorded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Quiet,
  Saved(Version),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
  Open {
    head: Version,
    notice: Notice,
  },
  Saving {
    head: Version,
    edit: Edit,
  },
  Checking {
    head: Version,
    edit: Edit,
  },
  Held {
    head: Version,
    edit: Edit,
    reason: Reason,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
  Save(Edit),
  Committed(Operation, Version),
  Refused(Operation, Reason),
  Lost(Operation),
  Receipt(Operation, Option<Version>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  Commit(Edit),
  Lookup(Operation),
}

pub struct Save;

type Turn = SingleTransition<State, Action>;

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Action::Commit(_) | Action::Lookup(_) => &[Service::FileSystem],
    })
  }
}

impl State {
  pub fn head(self) -> Result<Version, Never> {
    Ok(match self {
      Self::Open { head, .. }
      | Self::Saving { head, .. }
      | Self::Checking { head, .. }
      | Self::Held { head, .. } => head,
    })
  }

  pub fn file(self) -> Result<File, Never> {
    let Ok(head) = self.head();
    Ok(head.file)
  }
}

#[doc = "Owner = the editor holding the file grant and one pending edit"]
#[doc = "Lifetime = 1 transition per request, with external waits bounded by the file provider"]
#[doc = "Cost = 1 fixed-size edit and at most one file effect per turn"]
#[doc = "Failure = hold the unsaved edit and retain the previous head"]
#[doc = "Recovery = look up the receipt before retrying an uncertain commit"]
#[doc = "Late events = require the pending operation and validate the returned file and revision"]
#[doc = "Authorize Initialize by the editor reopening this file -> Lookup"]
#[doc = "Authorize Save by the editor with write access to the base -> Commit"]
#[doc = "Authorize Lost by the transport for this operation -> Lookup"]
#[doc = "Authorize Committed by the file owner -> none"]
#[doc = "Authorize Refused by the file owner -> none"]
#[doc = "Authorize Receipt by the file owner -> none"]
impl SingleEffectMachine for Save {
  type Input = Version;
  type State = State;
  type Request = Event;
  type Effect = Action;

  fn initialize(head: &Version, previous: Option<State>) -> Result<Turn, Never> {
    match previous {
      None => current(*head, Notice::Quiet),
      Some(saved) => {
        let Ok(file) = saved.file();

        match Identity::SCHEMA.equivalent(&file, &head.file) {
          Ok(Equivalence::Equal) => restore(saved),
          Ok(Equivalence::Different) => current(*head, Notice::Quiet),
        }
      }
    }
  }

  fn handle(state: State, event: Event) -> Result<Turn, Never> {
    match event {
      Event::Save(edit) => begin(state, edit),
      Event::Committed(operation, version) => {
        complete(state, operation, |head, edit| adopt(head, edit, version))
      }
      Event::Refused(operation, reason) => {
        complete(state, operation, |head, edit| held(head, edit, reason))
      }
      Event::Lost(operation) => complete(state, operation, lookup),
      Event::Receipt(operation, found) => complete(state, operation, |head, edit| match found {
        Some(version) => adopt(head, edit, version),
        None => held(head, edit, Reason::Unrecorded),
      }),
    }
  }
}

fn current(head: Version, notice: Notice) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Open { head, notice },
    effect: None,
  })
}

fn held(head: Version, edit: Edit, reason: Reason) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Held { head, edit, reason },
    effect: None,
  })
}

fn stay(state: State) -> Result<Turn, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn commit(head: Version, edit: Edit) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Saving { head, edit },
    effect: Some(Action::Commit(edit)),
  })
}

fn lookup(head: Version, edit: Edit) -> Result<Turn, Never> {
  Ok(Turn {
    state: State::Checking { head, edit },
    effect: Some(Action::Lookup(edit.operation)),
  })
}

fn restore(state: State) -> Result<Turn, Never> {
  match state {
    State::Open { head, .. } => current(head, Notice::Quiet),
    State::Held { head, edit, reason } => held(head, edit, reason),
    State::Saving { head, edit } | State::Checking { head, edit } => lookup(head, edit),
  }
}

fn begin(state: State, edit: Edit) -> Result<Turn, Never> {
  match state {
    State::Open { head, .. } => open_save(head, edit),
    State::Held {
      head,
      edit: saved,
      reason,
    } => held_save(head, saved, reason, edit),
    State::Saving { .. } | State::Checking { .. } => stay(state),
  }
}

fn open_save(head: Version, edit: Edit) -> Result<Turn, Never> {
  match Identity::SCHEMA.equivalent(&edit.base, &head) {
    Ok(Equivalence::Equal) => commit(head, edit),
    Ok(Equivalence::Different) => held(head, edit, Reason::Stale),
  }
}

fn held_save(head: Version, saved: Edit, reason: Reason, edit: Edit) -> Result<Turn, Never> {
  match Identity::SCHEMA.equivalent(&edit.operation, &saved.operation) {
    Ok(Equivalence::Equal) => held(head, saved, reason),
    Ok(Equivalence::Different) => open_save(head, edit),
  }
}

fn complete(
  state: State,
  operation: Operation,
  settle: impl FnOnce(Version, Edit) -> Result<Turn, Never>,
) -> Result<Turn, Never> {
  match state {
    State::Saving { head, edit } | State::Checking { head, edit } => {
      match Identity::SCHEMA.equivalent(&edit.operation, &operation) {
        Ok(Equivalence::Equal) => settle(head, edit),
        Ok(Equivalence::Different) => stay(state),
      }
    }
    State::Open { .. } | State::Held { .. } => stay(state),
  }
}

fn adopt(head: Version, edit: Edit, version: Version) -> Result<Turn, Never> {
  let expected = Version {
    file: edit.base.file,
    revision: edit.revision,
  };

  match Identity::SCHEMA.equivalent(&version, &expected) {
    Ok(Equivalence::Equal) => current(version, Notice::Saved(version)),
    Ok(Equivalence::Different) => held(head, edit, Reason::Mismatch),
  }
}
