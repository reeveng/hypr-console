//! The parent relation uses immutable IDs. The version store holds only the
//! final component, so moving a directory never rewrites its descendants.
use super::{
  Change, Error, File, FileId, ROOT, Version,
  change::Save,
  check_content,
  watch::{Event, Log},
};
use alloc::{collections::BTreeMap, string::String};
use console_core_effect::{
  filesystem::{DirectoryEntry, Item, ItemKind},
  path,
};
use console_operating_system_consoleos_file_versions::{Content, Files, Operation, Path};
use core::cmp::Ordering;

#[derive(Clone, Copy)]
struct Entry {
  parent: Option<FileId>,
  kind: ItemKind,
}

#[derive(Clone, Copy)]
struct Receipt {
  base: [u8; 32],
  version: Version,
}

pub(super) struct Catalog {
  pub(super) namespace: u128,
  issued: u128,
  entries: BTreeMap<FileId, Entry>,
  files: Files<Content>,
  receipts: BTreeMap<(u128, u128), Receipt>,
  pub(super) changes: Log,
}

impl Catalog {
  pub(super) fn new(namespace: u128) -> Result<Self, Error> {
    let Ok(mut files) = Files::new(Content);
    files.apply_one(&Operation::Create {
      file: ROOT,
      at: Path(String::new()),
      bytes: &[],
    })?;
    let root = Entry {
      parent: None,
      kind: ItemKind::Directory,
    };
    Ok(Self {
      namespace,
      issued: 1,
      entries: BTreeMap::from([(ROOT, root)]),
      files,
      receipts: BTreeMap::new(),
      changes: Log::default(),
    })
  }

  pub(super) fn file(&self, id: FileId) -> Result<File, Error> {
    Ok(File {
      namespace: self.namespace,
      identity: id.0,
    })
  }

  pub(super) fn next(&self) -> Result<FileId, Error> {
    let next = self.issued.checked_add(1).ok_or(Error::IdentityExhausted)?;
    Ok(FileId(next.to_be_bytes()))
  }

  pub(super) fn head(&self, id: FileId) -> Result<Version, Error> {
    let head = self.files.head(id)?;
    let Ok(revision) = head.bytes();
    let file = self.file(id)?;
    Ok(Version { file, revision })
  }

  pub(super) fn verify(&self, id: FileId, revision: [u8; 32]) -> Result<(), Error> {
    let head = self.head(id)?;
    (head.revision == revision)
      .then_some(())
      .ok_or(Error::Stale)
  }

  fn entry(&self, id: FileId) -> Result<Entry, Error> {
    let _live = self.files.head(id)?;
    self.entries.get(&id).copied().ok_or(Error::Corrupt)
  }

  pub(super) fn parent(&self, id: FileId) -> Result<FileId, Error> {
    let entry = self.entry(id)?;
    entry.parent.ok_or(Error::Root)
  }

  pub(super) fn snapshot(&self, id: FileId, revision: [u8; 32]) -> Result<&[u8], Error> {
    let entry = self.entry(id)?;

    match entry.kind {
      ItemKind::Directory => Err(Error::IsDirectory),
      ItemKind::File => self.files.read_revision(id, revision).map_err(Error::from),
    }
  }

  fn children(
    &self,
    parent: FileId,
    after: Option<FileId>,
  ) -> Result<impl Iterator<Item = (FileId, ItemKind)> + '_, Error> {
    use core::ops::Bound;
    let folder = self.entry(parent)?;

    match folder.kind {
      ItemKind::File => return Err(Error::NotDirectory),
      ItemKind::Directory => {}
    }

    let start = match after {
      Some(id) => Bound::Excluded(id),
      None => Bound::Unbounded,
    };
    Ok(
      self
        .entries
        .range((start, Bound::Unbounded))
        .flat_map(move |(id, entry)| (entry.parent == Some(parent)).then_some((*id, entry.kind))),
    )
  }

  pub(super) fn next_child<'a>(
    &self,
    parent: FileId,
    after: Option<FileId>,
    buffer: &'a mut [u8],
  ) -> Result<Option<DirectoryEntry<'a>>, Error> {
    let mut children = self.children(parent, after)?;
    let (id, kind) = match children.next() {
      Some(child) => child,
      None => return Ok(None),
    };
    let file = self.file(id)?;
    let path = self.files.path(id)?;
    let required = u8::try_from(path.0.len()).map_err(|_| Error::Corrupt)?;
    let target = buffer
      .get_mut(..path.0.len())
      .ok_or(Error::NameBufferTooSmall { required })?;

    for (byte, value) in target.iter_mut().zip(path.0.bytes()) {
      *byte = value;
    }

    let name = core::str::from_utf8(target).map_err(|_| Error::Corrupt)?;
    Ok(Some(DirectoryEntry {
      item: Item { file, kind },
      name,
    }))
  }

  fn child(&self, parent: FileId, name: &str) -> Result<Option<FileId>, Error> {
    path::validate(name).map_err(|_| Error::InvalidName)?;
    let _length = u8::try_from(name.len()).map_err(|_| Error::TooLong)?;
    let children = self.children(parent, None)?;

    for (id, _) in children {
      let path = self.files.path(id)?;

      match path.0.as_str().cmp(name) {
        Ordering::Equal => return Ok(Some(id)),
        Ordering::Less | Ordering::Greater => {}
      }
    }

    Ok(None)
  }

  pub(super) fn lookup(&self, parent: FileId, name: &str) -> Result<Item, Error> {
    let found = self.child(parent, name)?;
    let id = found.ok_or(Error::NotFound)?;
    let file = self.file(id)?;
    let entry = self.entry(id)?;
    Ok(Item {
      file,
      kind: entry.kind,
    })
  }

  fn destination(&self, id: FileId, parent: FileId, name: &str) -> Result<(), Error> {
    let child = self.child(parent, name)?;

    match child.map(|existing| existing.cmp(&id)) {
      Some(Ordering::Less | Ordering::Greater) => return Err(Error::NameTaken),
      Some(Ordering::Equal) | None => {}
    }

    let mut ancestor = parent;

    for _ in self.entries.keys() {
      (ancestor != id).then_some(()).ok_or(Error::Cycle)?;
      let entry = self.entry(ancestor)?;

      match entry.parent {
        None => return Ok(()),
        Some(next) => ancestor = next,
      }
    }

    Err(Error::Corrupt)
  }

  pub(super) fn receipt(&self, key: Save, base: Version) -> Result<Option<Version>, Error> {
    match self.receipts.get(&(key.user.0, key.operation.0)) {
      None => Ok(None),
      Some(old) => ((old.base, old.version.file) == (base.revision, base.file))
        .then_some(Some(old.version))
        .ok_or(Error::ReceiptMismatch),
    }
  }

  pub(super) fn apply(&mut self, change: Change<'_>) -> Result<Version, Error> {
    match change {
      Change::Create {
        id,
        parent,
        name,
        kind,
        bytes,
      } => {
        let expected = self.next()?;
        (expected == id).then_some(()).ok_or(Error::Corrupt)?;

        match (kind, bytes) {
          (ItemKind::Directory, [_, ..]) => return Err(Error::IsDirectory),
          (ItemKind::File, _) | (ItemKind::Directory, []) => {}
        }

        check_content(bytes)?;
        self.destination(id, parent, name)?;
        self.files.apply_one(&Operation::Create {
          file: id,
          at: Path(String::from(name)),
          bytes,
        })?;
        let _fresh = self.entries.insert(
          id,
          Entry {
            parent: Some(parent),
            kind,
          },
        );
        self.issued = u128::from_be_bytes(id.0);
        let version = self.head(id)?;
        let Ok(()) = self.changes.record(parent, Event::ChildrenChanged);
        Ok(version)
      }
      Change::Move { id, parent, name } => self.relocate(id, parent, name),
      Change::Remove(id) => self.remove(id),
      Change::Write {
        id,
        base,
        save,
        bytes,
      } => self.replace(id, base, save, bytes),
    }
  }

  fn remove(&mut self, id: FileId) -> Result<Version, Error> {
    let parent = self.parent(id)?;

    for entry in self.entries.values() {
      match entry.parent.map(|directory| directory.cmp(&id)) {
        Some(Ordering::Equal) => return Err(Error::DirectoryNotEmpty),
        Some(Ordering::Less | Ordering::Greater) | None => {}
      }
    }

    let last = self.head(id)?;
    self.files.apply_one(&Operation::Delete { file: id })?;
    let _retired = self.entries.remove(&id);
    let Ok(()) = self.changes.record(id, Event::Removed);
    let Ok(()) = self.changes.record(parent, Event::ChildrenChanged);
    Ok(last)
  }

  fn relocate(&mut self, id: FileId, parent: FileId, name: &str) -> Result<Version, Error> {
    let previous = self.parent(id)?;
    self.destination(id, parent, name)?;
    let current = self.head(id)?;
    let old_name = self.files.path(id)?;

    let (event, departure) = match previous.cmp(&parent) {
      Ordering::Equal => match old_name.0.as_str().cmp(name) {
        Ordering::Equal => return Ok(current),
        Ordering::Less | Ordering::Greater => (Event::Renamed, None),
      },
      Ordering::Less | Ordering::Greater => (Event::Moved, Some(previous)),
    };

    let entry = self.entries.get_mut(&id).ok_or(Error::Corrupt)?;
    self.files.apply_one(&Operation::Rename {
      file: id,
      to: Path(String::from(name)),
    })?;
    entry.parent = Some(parent);
    let Ok(()) = self.changes.record(id, event);
    let Ok(()) = self.changes.record(parent, Event::ChildrenChanged);

    match departure {
      None => {}
      Some(source) => {
        let Ok(()) = self.changes.record(source, Event::ChildrenChanged);
      }
    }

    Ok(current)
  }

  fn replace(
    &mut self,
    id: FileId,
    base: [u8; 32],
    save: Option<Save>,
    bytes: &[u8],
  ) -> Result<Version, Error> {
    check_content(bytes)?;
    self.verify(id, base)?;
    let _previous = self.snapshot(id, base)?;
    let from = self.files.head(id)?;
    let key = save.map(|key| (key.user.0, key.operation.0));

    match key.and_then(|pair| self.receipts.get(&pair)) {
      Some(Receipt { .. }) => return Err(Error::ReceiptMismatch),
      None => {}
    }

    self.files.apply_one(&Operation::Modify {
      file: id,
      from,
      bytes,
    })?;
    let version = self.head(id)?;

    match key {
      Some(pair) => {
        let _new = self.receipts.insert(pair, Receipt { base, version });
      }
      None => {}
    }

    let Ok(()) = self.changes.record(id, Event::Revised(version.revision));
    Ok(version)
  }
}
