//! Run the boot file manager's existing effects on an imported volume.
//! The exclusive client borrow covers validation and one journal mutation.
//! The projection admits two folders, four files, 26-byte paths and 80-byte
//! contents. A fifth child or an oversized value fails before any write.
//! Admission measures each granted version without reading its payload. Only
//! a listing packs legacy slots. Extract reads the one verified archive.
//! The supervisor refreshes the permit list between turns. New children
//! require their own grants even if the client created them.
//! Home and work need separate roots because grants follow file identity.
//! With a shared root, an edit through either name would change both listings.

use super::{BlockDevice, Client, Effect, File, Never, Permit, PlatformError, versioned};
use crate::files::directory::{self, Directory, Folders, Update};
use console_core_computer_concepts::BytePosition;
use console_core_effect::filesystem::{self, Access, ItemKind, Opened};
use console_core_number_conversion::checked_index;
use console_core_state_machine::distinct::Distinct;
use console_program_contract::configuration;

mod local;
pub use local::{Local, local};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E = super::Failure> {
  Directory(configuration::Error),
  Request(PlatformError<E>),
  MissingPermit(File, Access),
  NestedDirectory(File),
}

impl<E> From<configuration::Error> for Failure<E> {
  fn from(error: configuration::Error) -> Self {
    Self::Directory(error)
  }
}

impl<E> From<PlatformError<E>> for Failure<E> {
  fn from(error: PlatformError<E>) -> Self {
    Self::Request(error)
  }
}

pub struct View<'turn, D> {
  client: Client<'turn, D>,
  home: File,
  work: File,
}

impl<'turn, D: BlockDevice> Client<'turn, D> {
  pub fn folders(self, home: File, work: File) -> Result<View<'turn, D>, Failure> {
    let mut roots = Distinct::Current(home);
    let Ok(second_root) = roots.changed(work);

    match second_root {
      None => Err(Failure::Directory(configuration::Error::InvalidData)),
      Some(&work_root) => Ok(View {
        client: self,
        home,
        work: work_root,
      }),
    }
  }
}

trait Provider:
  filesystem::FileOpening<Error = Self::Fault>
  + filesystem::FileMeasuring<Error = Self::Fault>
  + filesystem::FileReading<Error = Self::Fault>
  + filesystem::DirectoryListing<Error = Self::Fault>
  + filesystem::ItemLookup<Error = Self::Fault>
  + filesystem::ItemCreating<Error = Self::Fault>
  + filesystem::ItemCopying<Error = Self::Fault>
  + filesystem::ItemMoving<Error = Self::Fault>
  + filesystem::ItemRemoving<Error = Self::Fault>
{
  type Fault: filesystem::Classify;
}

impl<D: BlockDevice> Provider for Client<'_, D> {
  type Fault = super::Failure;
}

impl<D: BlockDevice> Provider for versioned::Client<'_, D> {
  type Fault = versioned::Error;
}

enum Projection<'a> {
  Listing(&'a mut Directory),
  Admission { remaining: u8 },
}

struct Turn<'a, P> {
  client: &'a mut P,
  permits: &'a [Permit],
  home: File,
  work: File,
}

impl<'turn, D: BlockDevice> View<'turn, D> {
  fn turn(&mut self) -> Result<Turn<'_, Client<'turn, D>>, Never> {
    Ok(Turn {
      permits: self.client.permits,
      client: &mut self.client,
      home: self.home,
      work: self.work,
    })
  }
}

impl<D: BlockDevice> Folders for View<'_, D> {
  type Failure = Failure;

  fn directory(&mut self) -> Result<Directory, Failure> {
    let Ok(mut turn) = self.turn();
    turn.directory()
  }

  fn stage(&mut self, change: Update<'_>) -> Result<(), Failure> {
    let Ok(mut turn) = self.turn();
    turn.stage(change)
  }
}

impl<P: Provider> Turn<'_, P> {
  fn open(&mut self, file: File, access: Access) -> Result<Opened, Failure<P::Fault>> {
    let grant = self
      .permits
      .iter()
      .find_map(|permit| {
        let Ok(allowed) = permit.grant_for(file, access);
        allowed
      })
      .ok_or(Failure::MissingPermit(file, access))?;
    filesystem::open(grant, file, access)
      .run(self.client)
      .map_err(Failure::Request)
  }

  fn project(&mut self, mut target: Projection<'_>) -> Result<(), Failure<P::Fault>> {
    self.collect_folder(directory::Folder::Home, self.home, &mut target)?;
    self.collect_folder(directory::Folder::Work, self.work, &mut target)
  }

  fn collect_folder(
    &mut self,
    folder: directory::Folder,
    file: File,
    target: &mut Projection<'_>,
  ) -> Result<(), Failure<P::Fault>> {
    let parent = self.open(file, Access::Read)?;
    let mut after = None;
    let mut name = [0; 26];

    for _ in 0..=directory::MAX_FILES {
      let entry = filesystem::next_child(parent, after, &mut name).run(self.client)?;
      let child = match entry {
        Some(entry_data) => entry_data,
        None => return Ok(()),
      };

      self.project_child(folder, &child, target)?;
      after = Some(child.item.file);
    }

    Err(Failure::Directory(configuration::Error::Full))
  }

  fn project_child(
    &mut self,
    folder: directory::Folder,
    child: &filesystem::DirectoryEntry<'_>,
    target: &mut Projection<'_>,
  ) -> Result<(), Failure<P::Fault>> {
    match child.item.kind {
      ItemKind::Directory => return Err(Failure::NestedDirectory(child.item.file)),
      ItemKind::File => {}
    }

    let snapshot = self.open(child.item.file, Access::Read)?;

    match target {
      Projection::Listing(listing) => {
        let mut buffer = [0; 81];
        let content = self.read(snapshot, &mut buffer)?;
        listing.add_child(folder, child.name, content)?;
        Ok(())
      }
      Projection::Admission { remaining } => self.admit_child(snapshot, child.name, remaining),
    }
  }

  fn admit_child(
    &mut self,
    snapshot: Opened,
    name: &str,
    remaining: &mut u8,
  ) -> Result<(), Failure<P::Fault>> {
    directory::check_leaf(name)?;
    let next = remaining.checked_sub(1).ok_or(configuration::Error::Full)?;
    let size = filesystem::length(snapshot).run(self.client)?;

    match size.0 {
      0..=directory::MAX_CONTENT => *remaining = next,
      _ => return Err(Failure::Directory(configuration::Error::Full)),
    }

    Ok(())
  }

  fn read<'a>(
    &mut self,
    snapshot: Opened,
    buffer: &'a mut [u8; 81],
  ) -> Result<&'a [u8], Failure<P::Fault>> {
    let count = filesystem::read(snapshot, BytePosition(0), buffer).run(self.client)?;
    let size = checked_index(count.0).map_err(|_| configuration::Error::Full)?;
    let content = buffer.get(..size).ok_or(configuration::Error::Full)?;
    Ok(content)
  }

  fn parent<'a>(
    &mut self,
    path: &'a str,
    access: Access,
  ) -> Result<(Opened, &'a str), Failure<P::Fault>> {
    let (folder, name) = directory::Folder::parse(path)?;
    let file = match folder {
      directory::Folder::Home => self.home,
      directory::Folder::Work => self.work,
    };
    let parent = self.open(file, access)?;
    Ok((parent, name))
  }

  fn source(&mut self, path: &str, access: Access) -> Result<Opened, Failure<P::Fault>> {
    let (parent, name) = self.parent(path, Access::Read)?;
    let item = filesystem::lookup(parent, name).run(self.client)?;
    self.open(item.file, access)
  }

  fn create(&mut self, path: &str, bytes: &[u8]) -> Result<(), Failure<P::Fault>> {
    let (parent, name) = self.parent(path, Access::Edit)?;
    let _created = filesystem::create(parent, name, ItemKind::File, bytes).run(self.client)?;
    Ok(())
  }

  fn download(&mut self, bytes: &[u8; 80]) -> Result<(), Failure<P::Fault>> {
    let _member = directory::member(bytes)?;
    self.create(directory::ARCHIVE, bytes)
  }

  fn extract(&mut self) -> Result<(), Failure<P::Fault>> {
    let source = self.source(directory::ARCHIVE, Access::Read)?;
    let mut buffer = [0; 81];
    let archive = self.read(source, &mut buffer)?;
    let member = directory::member(archive)?;
    self.create(directory::EXTRACTED, member)
  }

  fn duplicate(&mut self, source: Opened, to: &str) -> Result<(), Failure<P::Fault>> {
    let (parent, name) = self.parent(to, Access::Edit)?;
    let _copy = filesystem::duplicate(source, parent, name).run(self.client)?;
    Ok(())
  }

  fn move_to(&mut self, source: Opened, to: &str) -> Result<(), Failure<P::Fault>> {
    let (parent, name) = self.parent(to, Access::Edit)?;
    filesystem::move_to(source, parent, name).run(self.client)?;
    Ok(())
  }

  fn delete(&mut self, path: &str) -> Result<(), Failure<P::Fault>> {
    let source = self.source(path, Access::Transfer)?;
    filesystem::remove(source).run(self.client)?;
    Ok(())
  }

  fn admit(&mut self, change: Update<'_>) -> Result<(), Failure<P::Fault>> {
    let reserved = match change {
      Update::Download(_) | Update::Extract | Update::Copy(_, _) => 1,
      Update::Move(_, _) | Update::Delete(_) => 0,
    };
    let remaining = directory::MAX_FILES
      .checked_sub(reserved)
      .ok_or(configuration::Error::Full)?;
    self.project(Projection::Admission { remaining })
  }
}

impl<P: Provider> Folders for Turn<'_, P> {
  type Failure = Failure<P::Fault>;

  fn directory(&mut self) -> Result<Directory, Self::Failure> {
    let Ok(mut snapshot) = Directory::empty();
    self.project(Projection::Listing(&mut snapshot))?;
    Ok(snapshot)
  }

  fn stage(&mut self, change: Update<'_>) -> Result<(), Self::Failure> {
    self.admit(change)?;

    match change {
      Update::Download(bytes) => self.download(bytes),
      Update::Extract => self.extract(),
      Update::Copy(from, to) => {
        let source = self.source(from, Access::Read)?;
        self.duplicate(source, to)
      }
      Update::Move(from, to) => {
        let source = self.source(from, Access::Transfer)?;
        self.move_to(source, to)
      }
      Update::Delete(path) => self.delete(path),
    }
  }
}
