//! Each dispatch checks the supplied grant against the exact object. Transfer
//! covers the object's name and removal. Creating a destination also requires
//! edit authority on its parent. Lookup never delegates the parent's grant.
use super::{
  Access, BlockDevice, Change, Client, Error, File, FileId, Grant, MAX_CONTENT, Version,
  change::Save,
  watch::{Poll, Subscription},
};
use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::filesystem::{self, Item, ItemKind, Opened};
use console_core_number_conversion::{checked_index, fixed_index};
use console_core_state_machine::identity::Operation;
use core::cmp::Ordering;

impl<D: BlockDevice> Client<'_, D> {
  #[doc = "Start after all confirmed changes for this live identity."]
  pub fn subscribe(&self, grant: Grant, file: File) -> Result<Subscription, Error> {
    let id = self.authorize(grant, file, Access::Read)?;
    let catalog = self.volume.current()?;
    let _live = catalog.head(id)?;
    let Ok(after) = catalog.changes.head(id);
    Ok(Subscription {
      user: self.user,
      grant,
      file,
      after,
    })
  }

  #[doc = "Read at most one confirmed event. A retained grant may drain a retired identity."]
  pub fn poll(&self, subscription: Subscription) -> Result<Poll, Error> {
    match self.user.0.cmp(&subscription.user.0) {
      core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => return Err(Error::Denied),
    }

    let id = self.authorize(subscription.grant, subscription.file, Access::Read)?;
    let catalog = self.volume.current()?;

    match catalog.head(id) {
      Ok(_) | Err(Error::Deleted) => catalog.changes.poll(subscription),
      Err(fault) => Err(fault),
    }
  }

  fn authorize(&self, grant: Grant, file: File, access: Access) -> Result<FileId, Error> {
    let catalog = self.volume.current()?;
    (file.namespace == catalog.namespace)
      .then_some(())
      .ok_or(Error::WrongNamespace)?;
    let permit = self
      .permits
      .iter()
      .find_map(
        |permit| match (permit.grant.0, permit.file).cmp(&(grant.0, file)) {
          Ordering::Equal => Some(permit),
          Ordering::Less | Ordering::Greater => None,
        },
      )
      .ok_or(Error::Denied)?;

    let Ok(allowed) = permit.grant_for(file, access);
    allowed.map(|_| FileId(file.identity)).ok_or(Error::Denied)
  }

  fn current(&self, document: Opened, access: Access) -> Result<FileId, Error> {
    let id = self.authorize(document.grant, document.version.file, access)?;
    let catalog = self.volume.current()?;
    catalog.verify(id, document.version.revision)?;
    Ok(id)
  }

  fn bytes(&self, source: Opened) -> Result<&[u8], Error> {
    let id = self.authorize(source.grant, source.version.file, Access::Read)?;
    let catalog = self.volume.current()?;
    catalog.snapshot(id, source.version.revision)
  }

  fn insert(
    &mut self,
    parent: FileId,
    name: &str,
    kind: ItemKind,
    bytes: &[u8],
  ) -> Result<Version, Error> {
    let catalog = self.volume.current()?;
    let id = catalog.next()?;
    self.volume.commit(Change::Create {
      id,
      parent,
      name,
      kind,
      bytes,
    })
  }
}

impl<D: BlockDevice> filesystem::FileOpening for Client<'_, D> {
  type Error = Error;

  fn open(&mut self, grant: Grant, file: File, access: Access) -> Result<Opened, Error> {
    let id = self.authorize(grant, file, access)?;
    let catalog = self.volume.current()?;
    let version = catalog.head(id)?;
    Ok(Opened { grant, version })
  }
}

impl<D: BlockDevice> filesystem::FileMeasuring for Client<'_, D> {
  type Error = Error;

  fn length(&mut self, document: Opened) -> Result<ByteCount, Error> {
    let bytes = self.bytes(document)?;
    let Ok(size) = fixed_index(bytes.len());
    Ok(ByteCount(size))
  }
}

impl<D: BlockDevice> filesystem::FileReading for Client<'_, D> {
  type Error = Error;

  fn read(
    &mut self,
    document: Opened,
    offset: BytePosition,
    into: &mut [u8],
  ) -> Result<ByteCount, Error> {
    let bytes = self.bytes(document)?;
    let start = checked_index(offset.0).map_err(|_| Error::OutOfRange)?;
    let tail = bytes.get(start..).ok_or(Error::OutOfRange)?;
    let source = tail
      .get(..into.len().min(tail.len()))
      .ok_or(Error::OutOfRange)?;

    for (byte, value) in into.iter_mut().zip(source) {
      *byte = *value;
    }

    let Ok(size) = fixed_index(source.len());
    Ok(ByteCount(size))
  }
}

impl<D: BlockDevice> filesystem::FileWriting for Client<'_, D> {
  type Error = Error;

  fn save(
    &mut self,
    operation: Operation,
    base: Opened,
    contents: &[u8],
  ) -> Result<Version, Error> {
    let id = self.authorize(base.grant, base.version.file, Access::Edit)?;
    let key = Save {
      user: self.user,
      operation,
    };
    let catalog = self.volume.current()?;
    let _live = catalog.head(id)?;

    let receipt = catalog.receipt(key, base.version)?;

    match receipt {
      Some(previous) => {
        let saved = catalog.snapshot(id, previous.revision)?;
        (saved == contents)
          .then_some(previous)
          .ok_or(Error::ReceiptMismatch)
      }
      None => self.volume.commit(Change::Write {
        id,
        base: base.version.revision,
        save: Some(key),
        bytes: contents,
      }),
    }
  }
}

impl<D: BlockDevice> filesystem::SaveReceipts for Client<'_, D> {
  type Error = Error;

  fn receipt(
    &mut self,
    document: Opened,
    operation: Operation,
  ) -> Result<Option<Version>, Error> {
    let id = self.authorize(document.grant, document.version.file, Access::Edit)?;
    let catalog = self.volume.current()?;
    let _base = catalog.snapshot(id, document.version.revision)?;
    catalog.receipt(
      Save {
        user: self.user,
        operation,
      },
      document.version,
    )
  }
}

impl<D: BlockDevice> filesystem::FileAppending for Client<'_, D> {
  type Error = Error;

  fn append(&mut self, document: Opened, contents: &[u8]) -> Result<Version, Error> {
    let id = self.current(document, Access::Edit)?;
    let old = self.bytes(document)?;
    let Ok(before) = fixed_index(old.len());
    let Ok(added) = fixed_index(contents.len());
    let length = before.checked_add(added).ok_or(Error::TooLong)?;

    match length {
      0..=MAX_CONTENT => {}
      _ => return Err(Error::TooLong),
    }

    let _addressable = checked_index(length).map_err(|_| Error::TooLong)?;
    let mut bytes = alloc::vec::Vec::new();
    bytes
      .try_reserve_exact(old.len().wrapping_add(contents.len()))
      .map_err(|_| Error::Full)?;
    bytes.extend_from_slice(old);
    bytes.extend_from_slice(contents);
    self.volume.commit(Change::Write {
      id,
      base: document.version.revision,
      save: None,
      bytes: &bytes,
    })
  }
}

impl<D: BlockDevice> filesystem::ItemCreating for Client<'_, D> {
  type Error = Error;

  fn create(
    &mut self,
    parent: Opened,
    name: &str,
    kind: ItemKind,
    contents: &[u8],
  ) -> Result<Version, Error> {
    let directory = self.current(parent, Access::Edit)?;
    self.insert(directory, name, kind, contents)
  }
}

impl<D: BlockDevice> filesystem::DirectoryListing for Client<'_, D> {
  type Error = Error;

  fn next_child<'a>(
    &mut self,
    parent: Opened,
    after: Option<File>,
    name: &'a mut [u8],
  ) -> Result<Option<filesystem::DirectoryEntry<'a>>, Error> {
    let directory = self.current(parent, Access::Read)?;
    let cursor = match after {
      None => None,
      Some(file) => {
        (file.namespace == parent.version.file.namespace)
          .then_some(())
          .ok_or(Error::WrongNamespace)?;
        Some(FileId(file.identity))
      }
    };
    let catalog = self.volume.current()?;
    catalog.next_child(directory, cursor, name)
  }
}

impl<D: BlockDevice> filesystem::ItemLookup for Client<'_, D> {
  type Error = Error;

  fn lookup(&mut self, parent: Opened, name: &str) -> Result<Item, Error> {
    let directory = self.current(parent, Access::Read)?;
    let catalog = self.volume.current()?;
    catalog.lookup(directory, name)
  }
}

impl<D: BlockDevice> filesystem::ItemCopying for Client<'_, D> {
  type Error = Error;

  fn duplicate(&mut self, source: Opened, parent: Opened, name: &str) -> Result<Version, Error> {
    let directory = self.current(parent, Access::Edit)?;
    let bytes = self.bytes(source)?;
    let copy = bytes.to_vec();
    self.insert(directory, name, ItemKind::File, &copy)
  }
}

impl<D: BlockDevice> filesystem::FileNaming for Client<'_, D> {
  type Error = Error;

  fn rename(&mut self, document: Opened, name: &str) -> Result<(), Error> {
    let id = self.current(document, Access::Transfer)?;
    let catalog = self.volume.current()?;
    let parent = catalog.parent(id)?;
    self
      .volume
      .commit(Change::Move { id, parent, name })
      .map(|_| ())
  }
}

impl<D: BlockDevice> filesystem::ItemMoving for Client<'_, D> {
  type Error = Error;

  fn move_to(&mut self, document: Opened, parent: Opened, name: &str) -> Result<(), Error> {
    let id = self.current(document, Access::Transfer)?;
    let directory = self.current(parent, Access::Edit)?;
    self
      .volume
      .commit(Change::Move {
        id,
        parent: directory,
        name,
      })
      .map(|_| ())
  }
}

impl<D: BlockDevice> filesystem::ItemRemoving for Client<'_, D> {
  type Error = Error;

  fn remove(&mut self, document: Opened) -> Result<(), Error> {
    let id = self.current(document, Access::Transfer)?;
    self.volume.commit(Change::Remove(id)).map(|_| ())
  }
}
