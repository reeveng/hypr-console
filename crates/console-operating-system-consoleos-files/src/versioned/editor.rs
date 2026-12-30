//! Interpret the existing editor machine. The editor keeps its original base and
//! bytes until confirmation. After an uncertain commit reopen the volume before
//! dispatching the lookup. A failed lookup leaves the machine checking.
use super::{Error, FileId, Version, check_content};
use console_core_effect::{
  filesystem::{self, Classify, FileWriting, Opened, PlatformError, SaveReceipts},
  portable::Effect,
};
use console_core_state_machine::identity::Operation;
use console_operating_system_consoleos_file_versions::{Content, VersionId};
use console_program_contract::save::{Action, Edit, Event};

pub fn prepare_edit(operation: Operation, base: Version, bytes: &[u8]) -> Result<Edit, Error> {
  check_content(bytes)?;
  let file = FileId(base.file.identity);
  let Ok(next) = VersionId::successor(file, base.revision, bytes, &Content);
  let Ok(revision) = next.bytes();
  Ok(Edit {
    operation,
    base,
    revision,
  })
}

#[doc = "An unconfirmed write requires lookup. Preserve definite failures for the caller."]
pub trait SaveFailure: Classify + From<Error> + Sized {
  fn settle(self, operation: Operation) -> Result<Event, Self>;
}

impl SaveFailure for Error {
  fn settle(self, operation: Operation) -> Result<Event, Self> {
    match self {
      Self::Uncertain => Ok(Event::Lost(operation)),
      Self::Denied
      | Self::WrongNamespace
      | Self::InvalidGeometry
      | Self::AlreadyFormatted
      | Self::Unformatted
      | Self::Corrupt
      | Self::Unavailable
      | Self::Full
      | Self::IdentityExhausted
      | Self::GrantLimit
      | Self::InvalidName
      | Self::NameTaken
      | Self::NotFound
      | Self::Deleted
      | Self::Stale
      | Self::ReceiptMismatch
      | Self::Root
      | Self::Cycle
      | Self::IsDirectory
      | Self::NotDirectory
      | Self::DirectoryNotEmpty
      | Self::TooLong
      | Self::NameBufferTooSmall { .. }
      | Self::OutOfRange
      | Self::History(_) => Err(self),
    }
  }
}

#[must_use = "run the action against the authenticated editor's client"]
pub fn dispatch<P, E: SaveFailure>(
  document: Opened,
  action: Action,
  bytes: &[u8],
) -> impl Effect<Event, PlatformError<E>, P>
where
  P: FileWriting<Error = E> + SaveReceipts<Error = E>,
{
  move |client: &mut P| match action {
    Action::Lookup(operation) => {
      let receipt = filesystem::receipt(document, operation).run(client)?;
      Ok(Event::Receipt(operation, receipt))
    }
    Action::Commit(edit) => {
      let expected = prepare_edit(edit.operation, document.version, bytes)
        .map_err(|error| PlatformError::from(("FileSystem", "save", E::from(error))))?;
      (expected == edit).then_some(()).ok_or_else(|| {
        PlatformError::from(("FileSystem", "save", E::from(Error::ReceiptMismatch)))
      })?;

      match filesystem::save(edit.operation, document, bytes).run(client) {
        Ok(version) => Ok(Event::Committed(edit.operation, version)),
        Err(PlatformError::SystemError {
          module,
          method,
          source,
          ..
        }) => source
          .settle(edit.operation)
          .map_err(|error| PlatformError::from((module, method, error))),
        Err(failure @ PlatformError::BadArgument { .. }) => Err(failure),
      }
    }
  }
}
