//! The direct dispatcher borrows input for one synchronous call. The reply
//! buffer stays private until the route accepts and delivers the response.
//! Each read returns at most one page. Writes use the volume's revision limit.

use super::{BlockDevice, Client, Failure, File, Grant, versioned};
use console_core_computer_concepts::{ByteCount, BytePosition};
use console_core_effect::filesystem::{
  Access, DirectoryEntry, DirectoryListing, FileAppending, FileMeasuring, FileNaming,
  FileOpening, FileReading, FileWriting, Item, ItemCopying, ItemCreating, ItemKind, ItemLookup,
  ItemMoving, ItemRemoving, Opened, SaveReceipts, Version,
};
use console_core_number_conversion::checked_index;
use console_core_state_machine::identity::Operation;

impl<D: BlockDevice> FileOpening for Client<'_, D> {
  type Error = Failure;

  fn open(&mut self, grant: Grant, file: File, access: Access) -> Result<Opened, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.open(grant, file, access))
  }
}

fn reply_buffer<'a, const CAPACITY: usize>(
  staging: &'a mut [u8; CAPACITY],
  destination: &[u8],
) -> Result<&'a mut [u8], Failure> {
  staging
    .get_mut(..destination.len().min(CAPACITY))
    .ok_or(Failure::MismatchedReply)
}

impl<D: BlockDevice> FileMeasuring for Client<'_, D> {
  type Error = Failure;

  fn length(&mut self, document: Opened) -> Result<ByteCount, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.length(document))
  }
}

impl<D: BlockDevice> FileReading for Client<'_, D> {
  type Error = Failure;

  fn read(
    &mut self,
    document: Opened,
    offset: BytePosition,
    into: &mut [u8],
  ) -> Result<ByteCount, Failure> {
    let mut page = [0; 4096];
    let buffer = reply_buffer(&mut page, into)?;
    let count = self.send(move |provider: &mut versioned::Client<'_, D>| {
      provider.read(document, offset, buffer)
    })?;
    let size = checked_index(count.0).map_err(|_| Failure::MismatchedReply)?;
    let source = page.get(..size).ok_or(Failure::MismatchedReply)?;
    let target = into.get_mut(..size).ok_or(Failure::MismatchedReply)?;

    for (byte, value) in target.iter_mut().zip(source) {
      *byte = *value;
    }

    Ok(count)
  }
}

impl<D: BlockDevice> FileWriting for Client<'_, D> {
  type Error = Failure;

  fn save(
    &mut self,
    operation: Operation,
    base: Opened,
    contents: &[u8],
  ) -> Result<Version, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.save(operation, base, contents))
  }
}

impl<D: BlockDevice> SaveReceipts for Client<'_, D> {
  type Error = Failure;

  fn receipt(
    &mut self,
    document: Opened,
    operation: Operation,
  ) -> Result<Option<Version>, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.receipt(document, operation))
  }
}

impl<D: BlockDevice> FileAppending for Client<'_, D> {
  type Error = Failure;

  fn append(&mut self, document: Opened, contents: &[u8]) -> Result<Version, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.append(document, contents))
  }
}

impl<D: BlockDevice> FileNaming for Client<'_, D> {
  type Error = Failure;

  fn rename(&mut self, document: Opened, name: &str) -> Result<(), Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.rename(document, name))
  }
}

impl<D: BlockDevice> ItemLookup for Client<'_, D> {
  type Error = Failure;

  fn lookup(&mut self, parent: Opened, name: &str) -> Result<Item, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.lookup(parent, name))
  }
}

impl<D: BlockDevice> ItemCreating for Client<'_, D> {
  type Error = Failure;

  fn create(
    &mut self,
    parent: Opened,
    name: &str,
    kind: ItemKind,
    contents: &[u8],
  ) -> Result<Version, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| {
      provider.create(parent, name, kind, contents)
    })
  }
}

impl<D: BlockDevice> ItemCopying for Client<'_, D> {
  type Error = Failure;

  fn duplicate(
    &mut self,
    source: Opened,
    parent: Opened,
    name: &str,
  ) -> Result<Version, Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.duplicate(source, parent, name))
  }
}

impl<D: BlockDevice> ItemMoving for Client<'_, D> {
  type Error = Failure;

  fn move_to(&mut self, document: Opened, parent: Opened, name: &str) -> Result<(), Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.move_to(document, parent, name))
  }
}

impl<D: BlockDevice> ItemRemoving for Client<'_, D> {
  type Error = Failure;

  fn remove(&mut self, document: Opened) -> Result<(), Failure> {
    self.send(|provider: &mut versioned::Client<'_, D>| provider.remove(document))
  }
}

impl<D: BlockDevice> DirectoryListing for Client<'_, D> {
  type Error = Failure;

  fn next_child<'a>(
    &mut self,
    parent: Opened,
    after: Option<File>,
    name: &'a mut [u8],
  ) -> Result<Option<DirectoryEntry<'a>>, Failure> {
    let mut staging = [0; 255];
    let buffer = reply_buffer(&mut staging, name)?;
    let entry = self.send(move |provider: &mut versioned::Client<'_, D>| {
      let output = buffer;
      provider.next_child(parent, after, output)
    })?;
    let child = match entry {
      Some(delivered) => delivered,
      None => return Ok(None),
    };
    let target = name
      .get_mut(..child.name.len())
      .ok_or(Failure::MismatchedReply)?;

    for (byte, value) in target.iter_mut().zip(child.name.bytes()) {
      *byte = value;
    }

    let delivered_name = core::str::from_utf8(target).map_err(|_| Failure::MismatchedReply)?;
    Ok(Some(DirectoryEntry {
      item: child.item,
      name: delivered_name,
    }))
  }
}
