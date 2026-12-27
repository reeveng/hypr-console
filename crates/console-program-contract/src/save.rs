//! The save machine owns the local head. A commit names the base version and
//! the operation. A lost reply is resolved from the receipt before a second
//! commit. Restoring a saved head keeps it when the caller still names the
//! same file, including when that caller last observed an older head. A
//! refusal leaves the head and keeps the unsaved edit.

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

        match Fit::from(file == head.file) {
          Fit::Same => restore(saved),
          Fit::Other => current(*head, Notice::Quiet),
        }
      }
    }
  }

  fn handle(state: State, event: Event) -> Result<Turn, Never> {
    match event {
      Event::Save(edit) => begin(state, edit),
      Event::Committed(operation, version) => committed(state, operation, version),
      Event::Refused(operation, reason) => refused(state, operation, reason),
      Event::Lost(operation) => lost(state, operation),
      Event::Receipt(operation, found) => receipt(state, operation, found),
    }
  }
}

#[derive(Clone, Copy)]
enum Fit {
  Same,
  Other,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Other,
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
    State::Saving { head, edit: saved } => busy(State::Saving { head, edit: saved }, saved, edit),
    State::Checking { head, edit: saved } => {
      busy(State::Checking { head, edit: saved }, saved, edit)
    }
  }
}

fn open_save(head: Version, edit: Edit) -> Result<Turn, Never> {
  match Fit::from(edit.base == head) {
    Fit::Same => commit(head, edit),
    Fit::Other => held(head, edit, Reason::Stale),
  }
}

fn held_save(head: Version, saved: Edit, reason: Reason, edit: Edit) -> Result<Turn, Never> {
  match Fit::from(edit.operation == saved.operation) {
    Fit::Same => held(head, saved, reason),
    Fit::Other => open_save(head, edit),
  }
}

fn busy(state: State, saved: Edit, edit: Edit) -> Result<Turn, Never> {
  match Fit::from(edit.operation == saved.operation) {
    Fit::Same | Fit::Other => stay(state),
  }
}

fn committed(state: State, operation: Operation, version: Version) -> Result<Turn, Never> {
  match state {
    State::Saving { head, edit } | State::Checking { head, edit } => {
      match Fit::from(edit.operation == operation) {
        Fit::Same => adopt(head, edit, version),
        Fit::Other => stay(state),
      }
    }
    State::Open { .. } | State::Held { .. } => stay(state),
  }
}

fn adopt(head: Version, edit: Edit, version: Version) -> Result<Turn, Never> {
  match same_edit(edit, version) {
    Ok(Fit::Same) => current(version, Notice::Saved(version)),
    Ok(Fit::Other) => held(head, edit, Reason::Mismatch),
  }
}

fn same_edit(
  edit: Edit,
  version: Version,
) -> ::core::result::Result<Fit, ::console_core_never::Never> {
  Ok(match Fit::from(version.file == edit.base.file) {
    Fit::Other => Fit::Other,
    Fit::Same => Fit::from(version.revision == edit.revision),
  })
}

fn refused(state: State, operation: Operation, reason: Reason) -> Result<Turn, Never> {
  match state {
    State::Saving { head, edit } | State::Checking { head, edit } => {
      match Fit::from(edit.operation == operation) {
        Fit::Same => held(head, edit, reason),
        Fit::Other => stay(state),
      }
    }
    State::Open { .. } | State::Held { .. } => stay(state),
  }
}

fn lost(state: State, operation: Operation) -> Result<Turn, Never> {
  match state {
    State::Saving { head, edit } | State::Checking { head, edit } => {
      match Fit::from(edit.operation == operation) {
        Fit::Same => lookup(head, edit),
        Fit::Other => stay(state),
      }
    }
    State::Open { .. } | State::Held { .. } => stay(state),
  }
}

fn receipt(state: State, operation: Operation, found: Option<Version>) -> Result<Turn, Never> {
  match state {
    State::Saving { head, edit } | State::Checking { head, edit } => {
      match Fit::from(edit.operation == operation) {
        Fit::Same => recorded(head, edit, found),
        Fit::Other => stay(state),
      }
    }
    State::Open { .. } | State::Held { .. } => stay(state),
  }
}

fn recorded(head: Version, edit: Edit, found: Option<Version>) -> Result<Turn, Never> {
  match found {
    Some(version) => adopt(head, edit, version),
    None => held(head, edit, Reason::Unrecorded),
  }
}
