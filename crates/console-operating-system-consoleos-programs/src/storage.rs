//! Resolve authority in the executing session. A one-use grant is spent after
//! authorization, even when the subsequent version check refuses the edit.
//! Borrow reads directly from history and submit at most one change per save.

use super::{Document, DocumentAccess, Fault, Permission, Session, Settings};
use console_core_state_machine::{
  identity::{Context, Grant},
  portable::{Effect, run_shared},
};
use console_operating_system_consoleos_file_versions::{
  Digest, FileId, Files, Operation, VersionId,
};
use core::cmp::Ordering;

#[must_use = "run the effect to read the current file version and its bytes"]
fn snapshot<'a, D: Digest + Clone + 'a>(
  file: FileId,
) -> impl Effect<Document<'a>, Fault, &'a Files<D>> {
  move |store: &mut &'a Files<D>| {
    let files = *store;
    let version = files.head(file)?;
    let bytes = files.read(file)?;
    Ok(Document { version, bytes })
  }
}

#[must_use = "run the effect to publish the edit against its base version"]
fn publish<D: Digest + Clone>(
  file: FileId,
  change: Document<'_>,
) -> impl Effect<VersionId, Fault, Files<D>> {
  move |files: &mut Files<D>| {
    let head = files.head(file)?;

    match head.cmp(&change.version) {
      Ordering::Less | Ordering::Greater => return Err(Fault::Stale),
      Ordering::Equal => {}
    }

    files.apply_one(&Operation::Modify {
      file,
      from: head,
      bytes: change.bytes,
    })?;
    files.head(file).map_err(Fault::Files)
  }
}

#[must_use = "run the effect to borrow the live context's settings"]
pub fn settings<'a, D: Digest + Clone + 'a, Role: DocumentAccess + 'a>(
  context: Context,
) -> impl Effect<Settings<'a>, Fault, &'a Session<D, Role>> {
  move |provider: &mut &'a Session<D, Role>| {
    let session = *provider;
    let running = session.live(context)?;
    let file = running.storage.file()?;
    let Document { version, bytes } = run_shared(snapshot(file), &session.files)?;
    Ok(Settings {
      file,
      version,
      bytes,
    })
  }
}

#[must_use = "run the effect to update the live context's settings"]
pub fn save_settings<D: Digest + Clone, Role: DocumentAccess>(
  context: Context,
  base: VersionId,
  bytes: &[u8],
) -> impl Effect<VersionId, Fault, Session<D, Role>> {
  move |session: &mut Session<D, Role>| {
    let running = session.live(context)?;
    let change = Document {
      version: base,
      bytes,
    };
    let file = running.storage.file()?;
    publish(file, change).run(&mut session.files)
  }
}

#[doc = "Inspect the borrowed document within the authorized turn. The result can"]
#[doc = "outlive the turn without retaining a reference to the session's file store."]
#[must_use = "run the effect to spend the read grant and inspect the document"]
pub fn read_document<D: Digest + Clone, Role: DocumentAccess, Value>(
  context: Context,
  grant: Grant,
  file: FileId,
  inspect: impl FnOnce(Document<'_>) -> Value,
) -> impl Effect<Value, Fault, Session<D, Role>> {
  move |session: &mut Session<D, Role>| session.read_document(context, grant, file).map(inspect)
}

#[must_use = "run the effect to spend the write grant and submit the revision"]
pub fn save_document<D: Digest + Clone, Role: DocumentAccess>(
  context: Context,
  grant: Grant,
  file: FileId,
  revision: Document<'_>,
) -> impl Effect<VersionId, Fault, Session<D, Role>> {
  move |session: &mut Session<D, Role>| {
    session.authorize_document(context, grant, file, Permission::Write)?;
    let running = session
      .running
      .get_mut(&context.0)
      .ok_or(Fault::NotRunning)?;
    let result = publish(file, revision).run(&mut session.files);
    running.documents.activity.finish(Permission::Write, result)
  }
}

impl<D: Digest + Clone, Role: DocumentAccess> Session<D, Role> {
  pub fn settings(&self, context: Context) -> Result<Settings<'_>, Fault> {
    run_shared(settings(context), self)
  }

  pub fn save_settings(
    &mut self,
    context: Context,
    base: VersionId,
    bytes: &[u8],
  ) -> Result<VersionId, Fault> {
    save_settings(context, base, bytes).run(self)
  }

  pub fn read_document(
    &mut self,
    context: Context,
    grant: Grant,
    file: FileId,
  ) -> Result<Document<'_>, Fault> {
    self.authorize_document(context, grant, file, Permission::Read)?;
    let running = self.running.get_mut(&context.0).ok_or(Fault::NotRunning)?;
    let result = run_shared(snapshot(file), &self.files);
    running.documents.activity.finish(Permission::Read, result)
  }

  pub fn save_document(
    &mut self,
    context: Context,
    grant: Grant,
    file: FileId,
    revision: Document<'_>,
  ) -> Result<VersionId, Fault> {
    save_document(context, grant, file, revision).run(self)
  }
}
