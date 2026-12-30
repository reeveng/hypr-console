//! The trusted supervisor supplies the active user's exclusive volume.
//! Resolve the two folders from its root and discard the root grant. For
//! each turn, enumerate at most four children plus one overflow check before
//! handing the shared projection its exact permits. No permit survives a turn.

use super::{
  Access, BlockDevice, Directory, Effect, Failure, File, Folders, ItemKind, Permit,
  PlatformError, Turn, Update, configuration, directory, filesystem, versioned,
};
use console_core_computer_concepts::Equality;
use console_core_number_conversion::checked_index;
use console_core_state_machine::identity::{Grant, User};
use directory::Folder;
use versioned::{Error, Volume};

#[cfg(test)]
mod tests;

impl From<Error> for Failure<Error> {
  fn from(error: Error) -> Self {
    Self::Request(PlatformError::from(("FileSystem", "access", error)))
  }
}

pub struct Local<'turn, D> {
  volume: &'turn mut Volume<D>,
  user: User,
  home: File,
  work: File,
}

#[doc = "Bind a trusted supervisor to the imported folders on one user's volume."]
#[doc = "The supervisor selects the volume. A user identity alone confers no authority."]
pub fn local<D: BlockDevice>(
  volume: &mut Volume<D>,
  user: User,
) -> Result<Local<'_, D>, Failure<Error>> {
  let root = volume
    .root()
    .map_err(|source| PlatformError::from(("FileSystem", "root", source)))?;
  let permits = [Permit {
    grant: Grant(1),
    file: root,
    access: Access::Read,
  }];
  let mut client = volume
    .client(user, &permits)
    .map_err(|source| PlatformError::from(("FileSystem", "client", source)))?;
  let parent = filesystem::open(Grant(1), root, Access::Read).run(&mut client)?;
  let home = resolve(&mut client, parent, "home")?;
  let work = resolve(&mut client, parent, "work")?;
  Ok(Local {
    volume,
    user,
    home,
    work,
  })
}

fn resolve(
  client: &mut impl filesystem::ItemLookup<Error = Error>,
  parent: filesystem::Opened,
  name: &str,
) -> Result<File, PlatformError<Error>> {
  let child = filesystem::lookup(parent, name).run(client)?;

  match child.kind {
    ItemKind::Directory => Ok(child.file),
    ItemKind::File => Err(PlatformError::from((
      "FileSystem",
      "lookup",
      Error::NotDirectory,
    ))),
  }
}

struct Rights<'a> {
  destination: Option<Folder>,
  transfer: Option<(Folder, &'a str)>,
}

impl<'a> Rights<'a> {
  fn requested(update: Option<Update<'a>>) -> Result<Self, configuration::Error> {
    let (to, from) = match update {
      None => (None, None),
      Some(Update::Download(_)) => (Some(directory::ARCHIVE), None),
      Some(Update::Extract) => (Some(directory::EXTRACTED), None),
      Some(Update::Copy(_, to)) => (Some(to), None),
      Some(Update::Move(from, to)) => (Some(to), Some(from)),
      Some(Update::Delete(path)) => (None, Some(path)),
    };
    let destination = to.map(Folder::parse).transpose()?;
    let transfer = from.map(Folder::parse).transpose()?;
    Ok(Self {
      destination: destination.map(|(folder, _)| folder),
      transfer,
    })
  }
}

struct Grants {
  permits: [Permit; 6],
  count: u64,
}

impl Grants {
  fn add_children<D: BlockDevice>(
    &mut self,
    listing: &mut versioned::Client<'_, D>,
    rights: &Rights<'_>,
    folder: Folder,
    permit: Permit,
  ) -> Result<(), Failure<Error>> {
    let parent = filesystem::open(permit.grant, permit.file, Access::Read).run(listing)?;
    let mut after = None;
    let mut name = [0; 26];

    for _ in 0..=directory::MAX_FILES {
      let next = filesystem::next_child(parent, after, &mut name).run(listing)?;
      let child = match next {
        Some(entry) => entry,
        None => return Ok(()),
      };
      let file = child.item.file;

      match child.item.kind {
        ItemKind::Directory => return Err(Failure::NestedDirectory(file)),
        ItemKind::File => {}
      }

      let position = checked_index(self.count).map_err(|_| configuration::Error::Full)?;
      let place = self
        .permits
        .get_mut(position)
        .ok_or(configuration::Error::Full)?;
      let count = self
        .count
        .checked_add(1)
        .ok_or(configuration::Error::Full)?;
      self.count = count;
      let access = match Equality::from(rights.transfer == Some((folder, child.name))) {
        Equality::Equal => Access::Transfer,
        Equality::Unequal => Access::Read,
      };
      *place = Permit {
        grant: Grant(self.count),
        file,
        access,
      };
      after = Some(file);
    }

    Err(Failure::Directory(configuration::Error::Full))
  }

  fn active(&mut self, rights: &Rights<'_>) -> Result<&[Permit], configuration::Error> {
    let [home, work, ..] = &mut self.permits;

    match rights.destination {
      Some(Folder::Home) => home.access = Access::Edit,
      Some(Folder::Work) => work.access = Access::Edit,
      None => {}
    }

    let count = checked_index(self.count).map_err(|_| configuration::Error::Full)?;
    self.permits.get(..count).ok_or(configuration::Error::Full)
  }
}

impl<D: BlockDevice> Local<'_, D> {
  fn with_turn<T>(
    &mut self,
    change: Option<Update<'_>>,
    perform: impl FnOnce(&mut Turn<'_, versioned::Client<'_, D>>) -> Result<T, Failure<Error>>,
  ) -> Result<T, Failure<Error>> {
    let rights = Rights::requested(change)?;
    let home = Permit {
      grant: Grant(1),
      file: self.home,
      access: Access::Read,
    };
    let work = Permit {
      grant: Grant(2),
      file: self.work,
      access: Access::Read,
    };
    let folders = [home, work];
    let mut listing = self
      .volume
      .client(self.user, &folders)
      .map_err(|source| PlatformError::from(("FileSystem", "client", source)))?;
    let mut grants = Grants {
      permits: [home, work, home, home, home, home],
      count: 2,
    };
    grants.add_children(&mut listing, &rights, Folder::Home, home)?;
    grants.add_children(&mut listing, &rights, Folder::Work, work)?;
    let active = grants.active(&rights)?;
    let mut client = self
      .volume
      .client(self.user, active)
      .map_err(|source| PlatformError::from(("FileSystem", "client", source)))?;
    perform(&mut Turn {
      client: &mut client,
      permits: active,
      home: self.home,
      work: self.work,
    })
  }
}

impl<D: BlockDevice> Folders for Local<'_, D> {
  type Failure = Failure<Error>;

  fn directory(&mut self) -> Result<Directory, Self::Failure> {
    self.with_turn(None, |turn| turn.directory())
  }

  fn stage(&mut self, change: Update<'_>) -> Result<(), Self::Failure> {
    self.with_turn(Some(change), |turn| turn.stage(change))
  }
}
