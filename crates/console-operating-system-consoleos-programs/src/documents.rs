//! Only the session owner can grant access. A program request carries its
//! context and file identity, never an assertion about who typed a command.
//! The kernel chooses program and generation. Only one question is pending
//! per context, and an answer must match the complete review. Storage adapters
//! bind each consumed authorization to the exact operation they forward.

use alloc::collections::BTreeMap;
use console_core_file_names::privacy::Visibility;
use console_core_state_machine::identity::{Context, Generation, Grant, Program};
use console_core_state_machine::single_flight;
use console_operating_system_consoleos_file_versions::{Digest, FileId, Path, VersionId};

use super::{DocumentAccess, Fault, Never, Session};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Permission {
  Read,
  Write,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Term {
  Once,
  UntilExit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Scope {
  File(FileId),
  Folder(Path),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Document<'a> {
  pub version: VersionId,
  pub bytes: &'a [u8],
}

struct Approval {
  scope: Scope,
  permission: Permission,
  term: Term,
}

#[derive(Default)]
pub(super) struct Grants {
  pending: single_flight::State<Review>,
  approvals: BTreeMap<u64, Approval>,
}

impl Grants {
  fn available(&self) -> Result<(), Fault> {
    match self.pending {
      single_flight::State::Idle => Ok(()),
      single_flight::State::Running(_) | single_flight::State::Stopped => Err(Fault::Denied),
    }
  }

  pub(super) fn stop(&mut self) -> Result<(), Never> {
    let Ok(()) = self.pending.stop();
    self.approvals.clear();
    Ok(())
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
  Deny,
  Allow(Term),
  AllowParentUntilExit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Review {
  pub program: Program,
  pub generation: Generation,
  pub context: Context,
  pub file: FileId,
  pub permission: Permission,
  sequence: u64,
}

impl<D: Digest + Clone, Role: DocumentAccess> Session<D, Role> {
  pub fn request_document(
    &mut self,
    context: Context,
    file: FileId,
    permission: Permission,
  ) -> Result<Review, Fault> {
    let running = self.live(context)?;
    running.documents.available()?;
    let program = running.program;
    let generation = running.generation;
    self.visible(file)?;
    let sequence = self.document_sequence()?;
    let review = Review {
      program,
      generation,
      context,
      file,
      permission,
      sequence,
    };
    let table = self.documents(context)?;
    let Ok(admitted) = table.pending.admit(review);
    admitted.ok_or(Fault::Denied)
  }

  pub fn review_path(&self, review: Review) -> Result<&Path, Fault> {
    let running = self.live(review.context)?;
    (running.documents.pending == single_flight::State::Running(review))
      .then_some(())
      .ok_or(Fault::Stale)?;
    self.visible(review.file)
  }

  pub fn decide_document(
    &mut self,
    review: Review,
    decision: Decision,
  ) -> Result<Option<Grant>, Fault> {
    let path = self.review_path(review)?;
    let choice = decision.scope(review.file, path);
    self.finish_review(review)?;
    let approved = choice?;

    match approved {
      None => Ok(None),
      Some((scope, term)) => self
        .approve_document(review.context, scope, review.permission, term)
        .map(Some),
    }
  }

  fn finish_review(&mut self, review: Review) -> Result<(), Fault> {
    let table = self.documents(review.context)?;
    let Ok(completed) = table.pending.complete(review);
    completed.map(|_| ()).ok_or(Fault::Stale)
  }

  fn document_sequence(&mut self) -> Result<u64, Fault> {
    let next = self.next_document.checked_add(1).ok_or(Fault::Exhausted)?;
    self.next_document = next;
    Ok(next)
  }

  pub fn approve_document(
    &mut self,
    context: Context,
    scope: Scope,
    permission: Permission,
    term: Term,
  ) -> Result<Grant, Fault> {
    let running = self.live(context)?;
    (running.documents.approvals.len() < 64)
      .then_some(())
      .ok_or(Fault::Exhausted)?;
    self.validate_scope(&scope)?;
    let next = self.document_sequence()?;
    let table = self.documents(context)?;
    let _previous = table.approvals.insert(
      next,
      Approval {
        scope,
        permission,
        term,
      },
    );
    Ok(Grant(next))
  }

  pub fn revoke_document(&mut self, context: Context, grant: Grant) -> Result<(), Fault> {
    let table = self.documents(context)?;
    table.approvals.remove(&grant.0).ok_or(Fault::Denied)?;
    Ok(())
  }

  fn documents(&mut self, context: Context) -> Result<&mut Grants, Fault> {
    self.live(context)?;
    let running = self.running.get_mut(&context.0).ok_or(Fault::NotRunning)?;
    Ok(&mut running.documents)
  }

  fn validate_scope(&self, scope: &Scope) -> Result<(), Fault> {
    match scope {
      Scope::File(file) => self.visible(*file).map(|_| ()),
      Scope::Folder(path) => validate(path),
    }
  }

  fn visible(&self, file: FileId) -> Result<&Path, Fault> {
    let path = self.files.path(file).map_err(|_| Fault::Denied)?;
    validate(path)?;
    Ok(path)
  }

  fn approval(&self, context: Context, grant: Grant) -> Result<&Approval, Fault> {
    let running = self.live(context)?;
    running
      .documents
      .approvals
      .get(&grant.0)
      .ok_or(Fault::Denied)
  }

  pub fn authorize_document(
    &mut self,
    context: Context,
    grant: Grant,
    file: FileId,
    permission: Permission,
  ) -> Result<(), Fault> {
    let approval = self.approval(context, grant)?;
    let path = self.visible(file)?;
    let term = approval.authorize(permission, file, path)?;

    match term {
      Term::Once => self.revoke_document(context, grant),
      Term::UntilExit => Ok(()),
    }
  }
}

impl Decision {
  fn scope(self, file: FileId, path: &Path) -> Result<Option<(Scope, Term)>, Fault> {
    match self {
      Self::Deny => Ok(None),
      Self::Allow(term) => Ok(Some((Scope::File(file), term))),
      Self::AllowParentUntilExit => {
        let (parent, _name) = path.0.rsplit_once('/').ok_or(Fault::Denied)?;
        let folder = approved_parent(parent)?;
        Ok(Some((Scope::Folder(folder), Term::UntilExit)))
      }
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit066_no_heap_after_init",
  expect(
    explicit066_no_heap_after_init,
    reason = "an approved folder must retain the exact name shown even if the file moves. Each context holds at most 64 grants and each path is bounded to 4096 bytes"
  )
)]
fn approved_parent(parent: &str) -> Result<Path, Fault> {
  let folder = Path(alloc::string::String::from(parent));
  validate(&folder)?;
  Ok(folder)
}

impl Approval {
  fn authorize(&self, permission: Permission, file: FileId, path: &Path) -> Result<Term, Fault> {
    (self.permission == permission)
      .then_some(())
      .ok_or(Fault::Denied)?;
    let within = match &self.scope {
      Scope::File(selected) => *selected == file,
      Scope::Folder(folder) => path
        .0
        .strip_prefix(&folder.0)
        .is_some_and(|suffix| suffix.starts_with('/')),
    };
    within.then_some(self.term).ok_or(Fault::Denied)
  }
}

fn validate(path: &Path) -> Result<(), Fault> {
  let name = match path.0.strip_prefix('/') {
    Some(absolute) => absolute,
    None => path.0.as_str(),
  };
  let Ok(visibility) = Visibility::of(name.as_bytes());
  matches!((visibility, path.0.len()), (Visibility::Visible, ..=4096))
    .then_some(())
    .ok_or(Fault::Denied)?;
  (!name.chars().any(char::is_control))
    .then_some(())
    .ok_or(Fault::Denied)?;
  name
    .split('/')
    .all(|part| !part.is_empty())
    .then_some(())
    .ok_or(Fault::Denied)
}
