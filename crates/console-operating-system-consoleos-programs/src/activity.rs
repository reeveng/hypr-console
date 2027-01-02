//! The trusted session owner can review the latest document decisions for a
//! live context. Keep only the action, scope kind and outcome. No caller-supplied
//! identifiers, grant values, file names, content, timestamps or external log.
//! The context pays for 16 entries, including the space to report refusals.

use super::{DocumentAccess, Fault, Never, Permission, Scope, Session, Term};
use console_core_state_machine::identity::Context;
use console_operating_system_consoleos_file_versions::Digest;
use core::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection {
  File,
  Folder,
}

impl Scope {
  pub(super) fn selection(&self) -> Result<Selection, Never> {
    Ok(match self {
      Self::File(_) => Selection::File,
      Self::Folder(_) => Selection::Folder,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
  Requested,
  Declined,
  Granted(Selection, Term),
  Revoked,
  Blocked,
  Authorized(Selection, Term),
  Completed,
  Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentEvent {
  pub permission: Permission,
  pub outcome: Outcome,
}

impl fmt::Display for DocumentEvent {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    let action = match self.permission {
      Permission::Read => "Document read",
      Permission::Write => "Document write",
    };
    let change = match self.outcome {
      Outcome::Requested => "requested",
      Outcome::Declined => "declined at review",
      Outcome::Granted(..) => "granted",
      Outcome::Revoked => "grant revoked",
      Outcome::Blocked => "blocked",
      Outcome::Authorized(..) => "authorized",
      Outcome::Completed => "completed",
      Outcome::Failed => "failed after authorization",
    };
    write!(output, "{action} {change}")?;

    self.outcome.write_scope(output)
  }
}

impl Outcome {
  fn write_scope(self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Outcome::Granted(selection, term) | Outcome::Authorized(selection, term) => {
        let scope = match selection {
          Selection::File => "file",
          Selection::Folder => "folder",
        };
        let duration = match term {
          Term::Once => "once",
          Term::UntilExit => "until exit",
        };
        write!(output, " ({scope}, {duration})")
      }
      Outcome::Requested
      | Outcome::Declined
      | Outcome::Revoked
      | Outcome::Blocked
      | Outcome::Completed
      | Outcome::Failed => Ok(()),
    }
  }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
  #[default]
  SinceClear,
  EarlierEventsDropped,
}

#[derive(Default)]
pub struct DocumentActivity {
  entries: [Option<DocumentEvent>; 16],
  coverage: Coverage,
}

impl DocumentActivity {
  pub fn coverage(&self) -> Result<Coverage, Never> {
    Ok(self.coverage)
  }

  #[doc = "Oldest retained observation first."]
  pub fn events(&self) -> Result<impl Iterator<Item = DocumentEvent> + '_, Never> {
    Ok(self.entries.iter().flatten().copied())
  }

  pub(super) fn record(&mut self, permission: Permission, outcome: Outcome) -> Result<(), Never> {
    let [first, ..] = &self.entries;
    self.coverage = first.map_or(self.coverage, |_| Coverage::EarlierEventsDropped);
    self.entries.rotate_left(1);
    let [.., last] = &mut self.entries;
    *last = Some(DocumentEvent {
      permission,
      outcome,
    });
    Ok(())
  }

  pub(super) fn finish<Value>(
    &mut self,
    permission: Permission,
    result: Result<Value, Fault>,
  ) -> Result<Value, Fault> {
    match result {
      Ok(value) => {
        let Ok(()) = self.record(permission, Outcome::Completed);
        Ok(value)
      }
      Err(fault) => {
        let Ok(()) = self.record(permission, Outcome::Failed);
        Err(fault)
      }
    }
  }
}

impl<D: Digest + Clone, Role: DocumentAccess> Session<D, Role> {
  pub fn document_activity(&self, context: Context) -> Result<&DocumentActivity, Fault> {
    let running = self.live(context)?;
    Ok(&running.documents.activity)
  }

  pub fn clear_document_activity(&mut self, context: Context) -> Result<(), Fault> {
    let documents = self.documents(context)?;
    documents.activity = DocumentActivity::default();
    Ok(())
  }
}
