//! A single-writer volume on an exclusive, bounded block grant. The storage owner
//! provisions one unique, nonzero namespace per volume and never forks it into
//! independent writers. A replica retains the original namespace and identity.
//! The journal is append-only. Replay rebuilds the identity counter, including
//! retired identities, and the same immutable versions and save receipts.
//!
//! The dispatcher supplies the authenticated user and live grant table for one
//! synchronous turn. Hold the table borrow through commit. Rebind after revocation.
//! Item IDs identify objects but confer no authority. A read grant covers the
//! object's retained versions. Directory lookups observe the current membership.
//! The caller owns the block grant and bounds each device call. Reserve memory
//! for the index, histories and the current record before mounting.
//!
//! During commit, the exclusive borrow hides the pending catalog. Refusal
//! restores the original catalog. Once writes start, only a confirmed commit
//! can unseal it.

use crate::journal::{self, Journal};
use console_core_effect::filesystem::{Access, Classify, File, SystemError, Version};
use console_core_number_conversion::fixed_index;
use console_core_state_machine::{
  Never,
  identity::{Grant, User},
};
use console_operating_system_consoleos_file_versions::{FileId, FilesError};
use console_program_contract::services::storage::BlockDevice;

mod catalog;
mod change;
mod client;
mod editor;
pub mod import;
pub mod provision;
pub mod staged;
pub mod watch;

pub use editor::{SaveFailure, dispatch, prepare_edit};

use catalog::Catalog;
use change::Change;

const ROOT: FileId = FileId(1_u128.to_be_bytes());
const MAX_BLOCKS: u64 = 8192;
const MAX_CONTENT: u64 = 1_048_576;
const MAX_PERMITS: u64 = 64;

fn check_content(bytes: &[u8]) -> Result<(), Error> {
  let Ok(length) = fixed_index(bytes.len());

  match length {
    0..=MAX_CONTENT => Ok(()),
    _ => Err(Error::TooLong),
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
  Denied,
  WrongNamespace,
  InvalidGeometry,
  AlreadyFormatted,
  Unformatted,
  Corrupt,
  Unavailable,
  Uncertain,
  Full,
  IdentityExhausted,
  GrantLimit,
  InvalidName,
  NameTaken,
  NotFound,
  Deleted,
  Stale,
  ReceiptMismatch,
  Root,
  Cycle,
  IsDirectory,
  NotDirectory,
  DirectoryNotEmpty,
  TooLong,
  NameBufferTooSmall { required: u8 },
  OutOfRange,
  History(FilesError),
}

impl From<journal::Error> for Error {
  fn from(error: journal::Error) -> Self {
    match error {
      journal::Error::Full => Self::Full,
      journal::Error::Corrupt => Self::Corrupt,
      journal::Error::Unavailable => Self::Unavailable,
      journal::Error::Uncertain => Self::Uncertain,
      journal::Error::WrongNamespace => Self::WrongNamespace,
    }
  }
}

impl From<FilesError> for Error {
  fn from(error: FilesError) -> Self {
    match error {
      FilesError::NotFound(_) => Self::NotFound,
      FilesError::Deleted(_) => Self::Deleted,
      FilesError::StaleVersion(_) => Self::Stale,
      FilesError::AlreadyExists(_)
      | FilesError::MissingContent(_)
      | FilesError::MissingVersion(_)
      | FilesError::InconsistentVersion(_)
      | FilesError::ContentCollision(_)
      | FilesError::VersionCollision(_) => Self::History(error),
    }
  }
}

impl Classify for Error {
  fn classify(&self) -> Result<SystemError, Never> {
    Ok(match self {
      Self::Denied | Self::Root | Self::WrongNamespace => SystemError::PermissionDenied,
      Self::InvalidName | Self::InvalidGeometry | Self::Cycle => SystemError::InvalidInput,
      Self::AlreadyFormatted | Self::NameTaken => SystemError::AlreadyExists,
      Self::NotFound | Self::Deleted | Self::Unformatted => SystemError::NotFound,
      Self::Stale | Self::ReceiptMismatch => SystemError::Stale,
      Self::Full => SystemError::StorageFull,
      Self::IdentityExhausted | Self::GrantLimit => SystemError::Exhausted,
      Self::Corrupt | Self::History(_) => SystemError::InvalidData,
      Self::Unavailable => SystemError::DeviceLost,
      Self::Uncertain => SystemError::BadResource,
      Self::IsDirectory => SystemError::IsADirectory,
      Self::NotDirectory => SystemError::NotADirectory,
      Self::DirectoryNotEmpty => SystemError::DirectoryNotEmpty,
      Self::TooLong => SystemError::TooLong,
      Self::OutOfRange | Self::NameBufferTooSmall { .. } => SystemError::OutOfRange,
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Permit {
  pub grant: Grant,
  pub file: File,
  pub access: Access,
}

impl Permit {
  #[doc = "Select this grant only for its own file. Edit and transfer each include read."]
  pub fn grant_for(&self, file: File, access: Access) -> Result<Option<Grant>, Never> {
    Ok(match (self.access, access) {
      (Access::Read | Access::Edit | Access::Transfer, Access::Read)
      | (Access::Edit, Access::Edit)
      | (Access::Transfer, Access::Transfer) => (self.file == file).then_some(self.grant),
      (Access::Read, Access::Edit | Access::Transfer)
      | (Access::Edit, Access::Transfer)
      | (Access::Transfer, Access::Edit) => None,
    })
  }
}

pub struct Client<'turn, D> {
  volume: &'turn mut Volume<D>,
  user: User,
  permits: &'turn [Permit],
}

pub struct Volume<D> {
  journal: Journal<D>,
  catalog: Result<Catalog, Error>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mount {
  Initialize,
  Recover,
}

#[doc = "Acquire the exclusive block grant once when the filesystem service starts."]
#[must_use = "provide the volume layer to the trusted service"]
pub fn layer<D: BlockDevice, Host: ?Sized>(
  mode: Mount,
  namespace: u128,
  blocks: u64,
  acquire: impl console_core_effect::portable::Effect<D, Error, Host>,
) -> impl console_core_effect::portable::Layer<Volume<D>, Error, Host> {
  console_core_effect::portable::layer::effect(move |host: &mut Host| {
    let _geometry = header(namespace, blocks)?;
    let device = acquire.run(host)?;

    match mode {
      Mount::Initialize => Volume::format(device, namespace, blocks),
      Mount::Recover => Volume::open(device, namespace, blocks),
    }
  })
}

fn header(namespace: u128, blocks: u64) -> Result<[u8; 16], Error> {
  match (namespace, blocks) {
    (0, _) => Err(Error::WrongNamespace),
    (_, 2..=MAX_BLOCKS) => {
      let mut bytes = *b"ITEMS001........";
      let length = bytes.last_chunk_mut::<8>().ok_or(Error::InvalidGeometry)?;
      *length = blocks.to_le_bytes();
      Ok(bytes)
    }
    _ => Err(Error::InvalidGeometry),
  }
}

impl<D: BlockDevice> Volume<D> {
  #[doc = "Initialize a fresh block grant. Never reformat an existing volume."]
  pub fn format(device: D, namespace: u128, blocks: u64) -> Result<Self, Error> {
    let first = header(namespace, blocks)?;
    let mut fresh = Ok(());
    let mut journal = Journal::open(device, namespace, blocks, &mut fresh, |status, _| {
      *status = Err(Error::AlreadyFormatted);
      Ok(())
    })?;
    fresh?;
    let catalog = Catalog::new(namespace)?;
    journal.append(&first)?;
    Ok(Self {
      journal,
      catalog: Ok(catalog),
    })
  }

  #[doc = "Rebuild from the complete committed prefix. An empty grant is never autoformatted."]
  pub fn open(device: D, namespace: u128, blocks: u64) -> Result<Self, Error> {
    let first = header(namespace, blocks)?;
    let mut recovered: Option<Catalog> = None;
    let journal = Journal::open(
      device,
      namespace,
      blocks,
      &mut recovered,
      |state, record| {
        match state {
          None => {
            (record == first)
              .then_some(())
              .ok_or(journal::Error::Corrupt)?;
            let root = Catalog::new(namespace).map_err(|_| journal::Error::Corrupt)?;
            *state = Some(root);
          }
          Some(catalog) => {
            let change = Change::decode(record).map_err(|_| journal::Error::Corrupt)?;
            let _restored = catalog.apply(change).map_err(|_| journal::Error::Corrupt)?;
          }
        }

        Ok(())
      },
    )?;
    let catalog = recovered.ok_or(Error::Unformatted)?;
    Ok(Self {
      journal,
      catalog: Ok(catalog),
    })
  }

  pub fn into_device(self) -> Result<D, Never> {
    self.journal.into_device()
  }

  fn current(&self) -> Result<&Catalog, Error> {
    self.catalog.as_ref().map_err(|error| *error)
  }

  pub fn root(&self) -> Result<File, Error> {
    let catalog = self.current()?;
    catalog.file(ROOT)
  }

  #[doc = "Only the trusted dispatcher holds the volume. Give applications the client."]
  pub fn client<'turn>(
    &'turn mut self,
    user: User,
    permits: &'turn [Permit],
  ) -> Result<Client<'turn, D>, Error> {
    let _ready = self.current()?;
    let Ok(count) = fixed_index(permits.len());

    match count {
      0..=MAX_PERMITS => Ok(Client {
        volume: self,
        user,
        permits,
      }),
      _ => Err(Error::GrantLimit),
    }
  }

  fn commit(&mut self, change: Change<'_>) -> Result<Version, Error> {
    let record = change.encode()?;
    self.journal.check_space(&record)?;
    let mut pending = core::mem::replace(&mut self.catalog, Err(Error::Uncertain))?;
    let version = match pending.apply(change) {
      Ok(version) => version,
      Err(refusal) => {
        self.catalog = Ok(pending);
        return Err(refusal);
      }
    };
    self.journal.append(&record)?;
    self.catalog = Ok(pending);
    Ok(version)
  }
}
