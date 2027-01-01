//! Files that are themselves, whatever they are called.
//!
//! A path file system makes the name the key: open a file and what the kernel
//! resolved was a string, rename it and the old string points at nothing, and
//! a handle that outlives the rename either follows an inode the model never
//! mentions or breaks. For a capability kernel that is the wrong way round. A
//! handle has to name one thing for as long as it is held, and a string is the
//! one thing a second process can change underneath it. So a file here is an
//! object with an identity, and a path is a relationship between an identity
//! and a string that the identity does not depend on.
//!
//! The model is pidvcs's, the version control in `~/Documents/projects/pidvcs`,
//! which was written to show that files rather than paths can carry an
//! identity and that everything else falls out of it. An identity is a number
//! supplied by the creator independently of the file contents. A version is immutable
//! and names its parent and its content, and the content lives in a store keyed
//! by its hash, so the same bytes are held once however many files hold them.
//! The caller supplies a `Digest`. The store compares bytes before sharing
//! content and refuses to reuse a version identity even across files.
//!
//! The file service preserves identity across changes to the name and contents.
//! A handle names an identity, so it keeps working across a rename, because a
//! rename changes a relationship and not the file. History is free, because a
//! write never overwrites: it adds a version whose parent is the one before,
//! and reading the past is walking parents. And a directory is a view rather
//! than an owner -- the names table is keyed by identity, two identities may
//! claim one path, and `collisions` reports it instead of refusing it, because
//! only a projection onto a tree needs paths to be unique and that restriction
//! belongs to the projection.
//!
//! A change is pidvcs's commit: create, modify, rename, delete, with no fifth
//! operation, applied as one set. `apply` folds the set over a copy and hands
//! back the new state only when every operation took, so a set that fails in
//! the middle leaves nothing half done; the copy is the whole state, which is
//! the price of saying that with values while there is no disk to journal to.
//!
//! ConsoleOS owns the file model. A client accesses it through a channel.
//! The kernel mediates the channel without interpreting paths or versions.

#![no_std]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use console_core_checksums::sha256::Sha256;
use console_core_never::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileId(pub [u8; 16]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentHash(pub [u8; 32]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct VersionId(ContentHash);

#[doc = "The ConsoleOS content digest shared by installed programs and versioned volumes."]
#[derive(Clone)]
pub struct Content;

impl Digest for Content {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    let mut hash = Sha256::default();

    for part in parts {
      let Ok(()) = hash.update(part);
    }

    let Ok(bytes) = hash.finalize();
    Ok(ContentHash(bytes))
  }
}

impl VersionId {
  #[doc = "Predict the exact revision a save will publish without modifying the store."]
  pub fn successor(
    file: FileId,
    base: [u8; 32],
    bytes: &[u8],
    digest: &impl Digest,
  ) -> Result<Self, Never> {
    let Ok(content) = digest.digest(bytes);
    StoredVersion {
      file,
      parent: Some(Self(ContentHash(base))),
      content,
    }
    .identity(digest)
  }

  pub fn bytes(self) -> Result<[u8; 32], Never> {
    let Self(ContentHash(bytes)) = self;
    Ok(bytes)
  }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Path(pub String);

pub trait Digest {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never>;

  fn digest(&self, bytes: &[u8]) -> Result<ContentHash, Never> {
    self.digest_parts([bytes])
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
  pub id: VersionId,
  pub parent: Option<VersionId>,
  pub content: ContentHash,
}

#[derive(Clone, Copy)]
struct StoredVersion {
  file: FileId,
  parent: Option<VersionId>,
  content: ContentHash,
}

impl StoredVersion {
  fn identity(self, digest: &impl Digest) -> Result<VersionId, Never> {
    let parent = match &self.parent {
      Some(VersionId(ContentHash(previous))) => previous,
      None => &[0; 32],
    };

    let fields: [&[u8]; 4] = [b"version\0", &self.file.0, parent, &self.content.0];
    let Ok(hash) = digest.digest_parts(fields);
    Ok(VersionId(hash))
  }

  fn checked(self, id: VersionId, digest: &impl Digest) -> Result<Version, FilesError> {
    let Ok(expected) = self.identity(digest);

    match expected.cmp(&id) {
      Ordering::Equal => Ok(Version {
        id,
        parent: self.parent,
        content: self.content,
      }),
      Ordering::Less | Ordering::Greater => Err(FilesError::InconsistentVersion(id)),
    }
  }
}

#[doc = "A change borrows its payload until application. Only new content is retained."]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation<'a> {
  Create {
    file: FileId,
    at: Path,
    bytes: &'a [u8],
  },
  Modify {
    file: FileId,
    from: VersionId,
    bytes: &'a [u8],
  },
  Rename {
    file: FileId,
    to: Path,
  },
  Delete {
    file: FileId,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collision {
  pub at: Path,
  pub claimed_by: Vec<FileId>,
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum FilesError {
    AlreadyExists(_file_id: FileId) => "a file with that identity already exists",
    NotFound(_file_id: FileId) => "there is no file with that identity",
    Deleted(_file_id: FileId) => "the file was deleted",
    StaleVersion(_file_id: FileId) =>
      "the file has changed since the version the change was made against",
    MissingVersion(_version_id: VersionId) => "a version the history names is not stored",
    MissingContent(_content_hash: ContentHash) =>
      "the content a version names is not stored",
    ContentCollision(_content_hash: ContentHash) =>
      "different file contents share a digest",
    VersionCollision(_version_id: VersionId) =>
      "a new file version would replace an existing version",
    InconsistentVersion(_version_id: VersionId) =>
      "a stored version disagrees with its identity or file",
  }
  fn format_file_error;
}

impl fmt::Display for FilesError {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    format_file_error(self, output)
  }
}

#[derive(Clone)]
pub struct Files<D> {
  digest: D,
  contents: BTreeMap<ContentHash, Vec<u8>>,
  versions: BTreeMap<VersionId, StoredVersion>,
  heads: BTreeMap<FileId, VersionId>,
  names: BTreeMap<FileId, Path>,
}

impl<D: Digest + Clone> Files<D> {
  pub fn new(digest: D) -> Result<Files<D>, Never> {
    Ok(Files {
      digest,
      contents: BTreeMap::new(),
      versions: BTreeMap::new(),
      heads: BTreeMap::new(),
      names: BTreeMap::new(),
    })
  }

  #[must_use = "the new state is the only place the change happened"]
  pub fn apply(&self, change: &[Operation<'_>]) -> Result<Files<D>, FilesError> {
    let mut draft = self.clone();

    for operation in change {
      draft.apply_one(operation)?;
    }

    Ok(draft)
  }

  pub fn head(&self, file: FileId) -> Result<VersionId, FilesError> {
    let version = self.live(file)?;
    Ok(version.id)
  }

  pub fn path(&self, file: FileId) -> Result<&Path, FilesError> {
    self.live(file)?;

    match self.names.get(&file) {
      Some(at) => Ok(at),
      None => Err(FilesError::NotFound(file)),
    }
  }

  pub fn read(&self, file: FileId) -> Result<&[u8], FilesError> {
    let version = self.live(file)?;

    self.content(version.content)
  }

  #[doc = "A file has a single append-only history. Every recorded revision for"]
  #[doc = "this live identity is reachable from its head, including after a rename."]
  pub fn read_revision(&self, file: FileId, revision: [u8; 32]) -> Result<&[u8], FilesError> {
    self.live(file)?;
    let id = VersionId(ContentHash(revision));
    let stored = self
      .versions
      .get(&id)
      .ok_or(FilesError::StaleVersion(file))?;

    match stored.file.cmp(&file) {
      Ordering::Equal => {
        let version = stored.checked(id, &self.digest)?;
        self.content(version.content)
      }
      Ordering::Less | Ordering::Greater => Err(FilesError::StaleVersion(file)),
    }
  }

  pub fn content(&self, hash: ContentHash) -> Result<&[u8], FilesError> {
    match self.contents.get(&hash) {
      Some(bytes) => Ok(bytes),
      None => Err(FilesError::MissingContent(hash)),
    }
  }

  pub fn hashes(&self) -> Result<Vec<ContentHash>, Never> {
    Ok(self.contents.keys().copied().collect())
  }

  pub fn history(&self, file: FileId) -> Result<Vec<Version>, FilesError> {
    let head = match self.heads.get(&file) {
      Some(head) => *head,
      None => return Err(FilesError::NotFound(file)),
    };

    (0..=self.versions.len())
      .scan(Some(head), |next, _| {
        let wanted = next.take()?;
        let found = self.version(file, wanted);

        *next = match &found {
          Ok(version) => version.parent,
          Err(_missing_version) => None,
        };

        Some(found)
      })
      .collect()
  }

  pub fn collisions(&self) -> Result<Vec<Collision>, Never> {
    let mut claims: BTreeMap<&Path, Vec<FileId>> = BTreeMap::new();

    for (file, at) in &self.names {
      claims.entry(at).or_default().push(*file);
    }

    Ok(
      claims
        .into_iter()
        .reject(|(_, claimed_by)| claimed_by.get(1).is_none())
        .map(|(at, claimed_by)| Collision {
          at: at.clone(),
          claimed_by,
        })
        .collect(),
    )
  }

  #[doc = "Apply a single operation in place. A refused operation leaves the store intact."]
  pub fn apply_one(&mut self, operation: &Operation<'_>) -> Result<(), FilesError> {
    match operation {
      Operation::Create { file, at, bytes } => {
        match self.heads.entry(*file) {
          alloc::collections::btree_map::Entry::Occupied(_) => {
            return Err(FilesError::AlreadyExists(*file));
          }
          alloc::collections::btree_map::Entry::Vacant(_) => {}
        }

        let version = self.record(*file, None, bytes)?;
        let _fresh = self.heads.insert(*file, version);
        let _named = self.names.insert(*file, at.clone());
      }
      Operation::Modify { file, from, bytes } => {
        let head = self.perform_modify(file, from)?;

        let version = self.record(*file, Some(head), bytes)?;
        let _replaced = self.heads.insert(*file, version);
      }
      Operation::Rename { file, to } => {
        self.live(*file)?;

        let _renamed = self.names.insert(*file, to.clone());
      }
      Operation::Delete { file } => {
        self.live(*file)?;

        let _removed = self.names.remove(file);
      }
    }

    Ok(())
  }

  fn perform_modify(&mut self, file: &FileId, from: &VersionId) -> Result<VersionId, FilesError> {
    let head = self.head(*file)?;

    match head.cmp(from) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Err(FilesError::StaleVersion(*file)),
    }

    Ok(head)
  }

  fn record(
    &mut self,
    file: FileId,
    parent: Option<VersionId>,
    bytes: &[u8],
  ) -> Result<VersionId, FilesError> {
    let Ok(content) = self.digest.digest(bytes);

    match self.contents.get(&content) {
      Some(stored) => match stored.as_slice().cmp(bytes) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => return Err(FilesError::ContentCollision(content)),
      },
      None => {}
    }

    let version = StoredVersion {
      file,
      parent,
      content,
    };
    let Ok(id) = version.identity(&self.digest);

    let vacant = match self.versions.entry(id) {
      alloc::collections::btree_map::Entry::Occupied(_) => {
        return Err(FilesError::VersionCollision(id));
      }
      alloc::collections::btree_map::Entry::Vacant(slot) => slot,
    };

    let _stored = self
      .contents
      .entry(content)
      .or_insert_with(|| bytes.to_vec());
    let _fresh = vacant.insert(version);

    Ok(id)
  }

  fn live(&self, file: FileId) -> Result<Version, FilesError> {
    match (self.names.get(&file), self.heads.get(&file)) {
      (Some(_), Some(head)) => self.version(file, *head),
      (None, Some(_)) => Err(FilesError::Deleted(file)),
      (Some(_) | None, None) => Err(FilesError::NotFound(file)),
    }
  }

  fn version(&self, file: FileId, id: VersionId) -> Result<Version, FilesError> {
    let stored = self
      .versions
      .get(&id)
      .ok_or(FilesError::MissingVersion(id))?;

    match stored.file.cmp(&file) {
      Ordering::Equal => stored.checked(id, &self.digest),
      Ordering::Less | Ordering::Greater => Err(FilesError::InconsistentVersion(id)),
    }
  }
}

#[cfg(kani)]
#[path = "../proofs/file_recovery.rs"]
mod file_recovery;
