//! Copy a borrowed compact directory into a dedicated volume. The trusted
//! installer holds both grants exclusively and bounds each device call.
//! Each of the two folders and four possible files commits separately. Reopen
//! after an uncertain commit and retry with the same source. Existing items
//! must match exactly. The installer never issues a save, move or removal.
//!
//! Validate all component names before changing the destination. Each local
//! grant lasts one turn and never enters the report. Verification reads one
//! byte beyond the largest compact entry to detect a matching prefix.

use super::{Access, BlockDevice, Client, Error, File, Grant, Permit, User, Volume};
use crate::directory::{Directory, Folder};
use console_core_computer_concepts::{BytePosition, Equality};
use console_core_effect::{
  filesystem::{self, ItemKind, Opened, PlatformError},
  path,
  portable::Effect,
};
use console_core_number_conversion::checked_index;
use console_program_contract::configuration;

type Slots<T> = [Option<T>; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImportedFile<'a> {
  pub path: &'a str,
  pub file: File,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Imported<'a> {
  pub home: File,
  pub work: File,
  pub files: Slots<ImportedFile<'a>>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Failure {
  Source(configuration::Error),
  InvalidName,
  Conflict(File),
  Volume(Error),
  Request(PlatformError<Error>),
}

impl From<Error> for Failure {
  fn from(error: Error) -> Self {
    Self::Volume(error)
  }
}

impl From<configuration::Error> for Failure {
  fn from(error: configuration::Error) -> Self {
    Self::Source(error)
  }
}

impl From<PlatformError<Error>> for Failure {
  fn from(error: PlatformError<Error>) -> Self {
    Self::Request(error)
  }
}

struct Source<'a> {
  folder: Folder,
  path: &'a str,
  name: &'a str,
  bytes: &'a [u8],
}

fn plan(source: &Directory) -> Result<Slots<Source<'_>>, Failure> {
  let mut files: Slots<_> = core::array::from_fn(|_| None);
  let mut slots = files.iter_mut();
  let Ok(entries) = source.entries();

  for result in entries {
    let entry = result?;
    let (folder, name) = Folder::parse(entry.name).map_err(|_| Failure::InvalidName)?;
    path::validate(name).map_err(|path::InvalidComponent| Failure::InvalidName)?;
    let slot = slots
      .next()
      .ok_or(Failure::Source(configuration::Error::Full))?;
    *slot = Some(Source {
      folder,
      path: entry.name,
      name,
      bytes: entry.data,
    });
  }

  Ok(files)
}

struct Installer<'a, D> {
  user: User,
  volume: &'a mut Volume<D>,
}

impl<D: BlockDevice> Installer<'_, D> {
  fn with_item<T>(
    &mut self,
    file: File,
    access: Access,
    request: impl FnOnce(Opened, &mut Client<'_, D>) -> Result<T, PlatformError<Error>>,
  ) -> Result<T, Failure> {
    let grant = Grant(1);
    let permits = [Permit {
      grant,
      file,
      access,
    }];
    let mut client = self.volume.client(self.user, &permits)?;
    let opened = filesystem::open(grant, file, access).run(&mut client)?;
    request(opened, &mut client).map_err(Failure::Request)
  }

  fn verify(&mut self, file: File, expected: &[u8]) -> Result<(), Failure> {
    let (bytes, count) = self.with_item(file, Access::Read, |opened, client| {
      let mut bytes = [0; 81];
      let count = filesystem::read(opened, BytePosition(0), &mut bytes).run(client)?;
      Ok((bytes, count))
    })?;
    let length = checked_index(count.0).map_err(|_| Error::OutOfRange)?;
    let actual = bytes.get(..length).ok_or(Error::OutOfRange)?;

    match Equality::from(actual == expected) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Failure::Conflict(file)),
    }
  }

  fn ensure(
    &mut self,
    parent: File,
    name: &str,
    kind: ItemKind,
    bytes: &[u8],
  ) -> Result<File, Failure> {
    let existing =
      self.with_item(
        parent,
        Access::Read,
        |opened, client| match filesystem::lookup(opened, name).run(client) {
          Ok(item) => Ok(Some(item)),
          Err(PlatformError::SystemError {
            source: Error::NotFound,
            ..
          }) => Ok(None),
          Err(error) => Err(error),
        },
      )?;
    let item = match existing {
      Some(item) => item,
      None => {
        let version = self.with_item(parent, Access::Edit, |opened, client| {
          filesystem::create(opened, name, kind, bytes).run(client)
        })?;
        return Ok(version.file);
      }
    };

    match (item.kind, kind) {
      (ItemKind::Directory, ItemKind::Directory) => {}
      (ItemKind::File, ItemKind::File) => self.verify(item.file, bytes)?,
      (ItemKind::Directory, ItemKind::File) | (ItemKind::File, ItemKind::Directory) => {
        return Err(Failure::Conflict(item.file));
      }
    }

    Ok(item.file)
  }
}

#[must_use = "run the import on the installer's dedicated destination volume"]
pub fn directory<D: BlockDevice>(
  user: User,
  source: &Directory,
) -> impl Effect<Imported<'_>, Failure, Volume<D>> {
  move |volume: &mut Volume<D>| {
    let entries = plan(source)?;
    let root = volume.root()?;
    let mut installer = Installer { user, volume };
    let home = installer.ensure(root, "home", ItemKind::Directory, &[])?;
    let work = installer.ensure(root, "work", ItemKind::Directory, &[])?;
    let mut files: Slots<_> = core::array::from_fn(|_| None);

    for (slot, entry) in files.iter_mut().zip(entries) {
      let source_file = match entry {
        Some(source_file) => source_file,
        None => continue,
      };
      let parent = match source_file.folder {
        Folder::Home => home,
        Folder::Work => work,
      };
      let file = installer.ensure(parent, source_file.name, ItemKind::File, source_file.bytes)?;
      *slot = Some(ImportedFile {
        path: source_file.path,
        file,
      });
    }

    Ok(Imported { home, work, files })
  }
}
