//! Associate reusable loudness measurements with the paths that use them.

use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Reader, filesystem, open_lock_file, read_prefix};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use super::super::{FileId, LoudnessServices, Measurement, Revision, cached};
use super::{Source, identity::AudioKey};
use crate::library::{DiskPresence, disk_presence};

const DIRECTORY: &str = "sources-v1";
const MAX_RECORD: u32 = 49_152;
const MAX_OWNER: u32 = 16_384;

struct Owner {
  path: PathBuf,
  file: FileId,
  audio: Option<AudioKey>,
}

pub(super) fn at(root: &Path, path: &Path) -> Result<PathBuf, Never> {
  let Ok(key) = AudioKey::for_path(path);

  Ok(root.join(DIRECTORY).join(key))
}

pub(super) fn lock(root: &Path, services: &mut impl LoudnessServices) -> io::Result<File> {
  filesystem::create_folders(root).run(services.files())?;
  let guard = open_lock_file(&root.join("owners.lock")).run(services.files())?;
  services.lock(&guard)?;

  Ok(guard)
}

pub(super) fn encode(
  source: &Source,
  audio: Option<&AudioKey>,
  measurement: &str,
) -> Result<String, Never> {
  let Ok(url) = console_operating_system_file_uniform_resource_locators::url(&source.path);
  let Ok(file) = source.file.name();
  let word = match audio {
    Some(key) => {
      let Ok(key_text) = key.text();
      key_text
    }
    None => "-",
  };

  Ok(format!("{url}\n{}\n{word}\n{measurement}", file.0))
}

fn owner(record: &str) -> io::Result<(Owner, &str)> {
  let (url, file_key, fingerprint, measurement) = owner_lines(record)?;
  let path = owner_path(url)?;
  let (device, inode) = owner_file(file_key)?;
  let audio = owner_audio(fingerprint)?;

  Ok((
    Owner {
      path,
      file: FileId { device, inode },
      audio,
    },
    measurement,
  ))
}

fn owner_lines(record: &str) -> io::Result<(&str, &str, &str, &str)> {
  let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid audio cache owner");
  let (url, after_path) = record.split_once('\n').ok_or_else(invalid)?;
  let (file_key, after_file) = after_path.split_once('\n').ok_or_else(invalid)?;
  let (fingerprint, measurement) = after_file.split_once('\n').ok_or_else(invalid)?;

  Ok((url, file_key, fingerprint, measurement))
}

fn owner_path(url: &str) -> io::Result<PathBuf> {
  let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid audio cache owner");
  let Ok(decoded) = console_operating_system_file_uniform_resource_locators::path(url);

  decoded.reject(|at| !at.is_absolute()).ok_or_else(invalid)
}

fn owner_file(file_key: &str) -> io::Result<(u64, u64)> {
  let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid audio cache owner");
  let (device_text, inode_text) = file_key.split_once('-').ok_or_else(invalid)?;
  let device = device_text.parse().map_err(io::Error::other)?;
  let inode = inode_text.parse().map_err(io::Error::other)?;

  Ok((device, inode))
}

fn owner_audio(fingerprint: &str) -> io::Result<Option<AudioKey>> {
  let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid audio cache owner");

  match fingerprint {
    "-" => Ok(None),
    _ => {
      let Ok(parsed) = AudioKey::parse(fingerprint);
      let key = parsed.ok_or_else(invalid)?;
      Ok(Some(key))
    }
  }
}

fn record(at: &Path, limit: u32, files: &mut impl Reader) -> io::Result<String> {
  let bytes = read_prefix(at, limit).run(files)?;
  String::from_utf8(bytes).map_err(io::Error::other)
}

pub(super) fn cached_at(
  root: &Path,
  source: &Source,
  stamp: &Revision,
  files: &mut impl Reader,
) -> Result<Option<Measurement>, Never> {
  let Ok(path) = at(root, &source.path);
  let text = match record(&path, MAX_RECORD, files) {
    Ok(text) => text,
    Err(_cache_unavailable) => return Ok(None),
  };

  match owner(&text) {
    Ok((held, measurement)) => cached_owner(held, measurement, source, stamp),
    Err(_invalid_owner) => Ok(None),
  }
}

fn cached_owner(
  held: Owner,
  measurement: &str,
  source: &Source,
  stamp: &Revision,
) -> Result<Option<Measurement>, Never> {
  match ((&held.path, &held.file) == (&source.path, &source.file)).then_some(measurement) {
    Some(payload) => cached(payload, stamp),
    None => Ok(None),
  }
}

struct Inventory {
  removed: Vec<(PathBuf, Owner)>,
  files: BTreeSet<FileId>,
  audio: BTreeSet<AudioKey>,
  coverage: Coverage,
}

fn listed_or_missing<T>(listed: io::Result<T>) -> io::Result<Option<T>> {
  match listed {
    Ok(found) => Ok(Some(found)),
    Err(fault) => missing_directory(fault),
  }
}

fn missing_directory<T>(fault: io::Error) -> io::Result<Option<T>> {
  match fault.kind().cmp(&ErrorKind::NotFound) {
    Ordering::Equal => Ok(None),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

enum Coverage {
  Complete,
  Incomplete,
}

impl Inventory {
  fn read(root: &Path, services: &mut impl LoudnessServices) -> io::Result<Self> {
    let mut inventory = Self {
      removed: Vec::new(),
      files: BTreeSet::new(),
      audio: BTreeSet::new(),
      coverage: Coverage::Complete,
    };
    let listed = filesystem::read_directory(root.join(DIRECTORY)).run(services.files());
    let existing = listed_or_missing(listed)?;
    let entries = match existing {
      Some(found) => found,
      None => return Ok(inventory),
    };

    for item in entries {
      inventory.take_entry(item, services)?;
    }

    Ok(inventory)
  }

  fn take_entry(
    &mut self,
    item: io::Result<filesystem::DirectoryEntry>,
    services: &mut impl LoudnessServices,
  ) -> io::Result<()> {
    let entry = item?;
    let name = entry.file_name();
    let spelling = match name.to_str() {
      Some(spelling) => spelling,
      None => return Ok(()),
    };
    let Ok(key) = AudioKey::parse(spelling);

    match key {
      Some(_record_name) => self.add_or_mark(entry.path(), services.files()),
      None => Ok(()),
    }
  }

  fn add_or_mark(
    &mut self,
    at: PathBuf,
    files: &mut (impl filesystem::FileSystem + Reader),
  ) -> io::Result<()> {
    match self.add(at, files) {
      Ok(()) => Ok(()),
      Err(fault) => {
        console_core_logging::debug!("could not check an audio cache owner: {fault}");
        self.coverage = Coverage::Incomplete;
        Ok(())
      }
    }
  }

  fn add(
    &mut self,
    at: PathBuf,
    files: &mut (impl filesystem::FileSystem + Reader),
  ) -> io::Result<()> {
    let text = record(&at, MAX_OWNER, files)?;
    let (held, _) = owner(&text)?;
    let presence = match disk_presence(&held.path, held.file.device).run(files) {
      Ok(presence) => presence,
      Err(fault) => {
        console_core_logging::debug!(
          "could not verify {} for cache cleanup: {fault}",
          held.path.display()
        );
        DiskPresence::Retain
      }
    };

    self.remember(at, held, presence)
  }

  fn remember(&mut self, at: PathBuf, held: Owner, presence: DiskPresence) -> io::Result<()> {
    match presence {
      DiskPresence::Removed => self.removed.push((at, held)),
      DiskPresence::Retain => {
        let Ok(()) = self.retain_owner(held);
      }
    }

    Ok(())
  }

  fn retain_owner(&mut self, held: Owner) -> Result<(), Never> {
    let _previous = self.files.insert(held.file);

    match held.audio {
      Some(key) => {
        let _previous = self.audio.insert(key);
      }
      None => {}
    }

    Ok(())
  }

  fn prune(self, root: &Path, files: &mut impl filesystem::FileSystem) -> io::Result<()> {
    match self.coverage {
      Coverage::Complete => prune_complete(self, root, files),
      Coverage::Incomplete => Ok(()),
    }
  }
}

fn prune_complete(
  inventory: Inventory,
  root: &Path,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  for (at, held) in inventory.removed {
    prune_one(
      root,
      Kept {
        files: &inventory.files,
        audio: &inventory.audio,
      },
      at,
      held,
      files,
    )?;
  }

  Ok(())
}

struct Kept<'a> {
  files: &'a BTreeSet<FileId>,
  audio: &'a BTreeSet<AudioKey>,
}

fn prune_one(
  root: &Path,
  kept: Kept<'_>,
  at: PathBuf,
  held: Owner,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  let presence = disk_presence(&held.path, held.file.device).run(files)?;

  match presence {
    DiskPresence::Removed => prune_kept(root, kept, at, held, files),
    DiskPresence::Retain => Ok(()),
  }
}

fn prune_kept(
  root: &Path,
  kept: Kept<'_>,
  at: PathBuf,
  held: Owner,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  match OwnerCoverage::from(kept.files.contains(&held.file)) {
    OwnerCoverage::Shared => {}
    OwnerCoverage::Orphaned => remove_old_revision(root, held.file, files)?,
  }

  drop_orphan_audio(root, kept.audio, held.audio, files)?;
  remove(&at, files)
}

fn drop_orphan_audio(
  root: &Path,
  audio_kept: &BTreeSet<AudioKey>,
  audio: Option<AudioKey>,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  match audio.reject(|key| audio_kept.contains(key)) {
    Some(key) => remove(&root.join("encoded-v1").join(key), files),
    None => Ok(()),
  }
}

fn remove_old_revision(
  root: &Path,
  id: FileId,
  files: &mut impl filesystem::FileSystem,
) -> io::Result<()> {
  let Ok(name) = id.name();
  remove(&root.join("revisions").join(&name), files)?;
  remove(&root.join(name), files)
}

fn remove(at: &Path, files: &mut impl filesystem::FileSystem) -> io::Result<()> {
  filesystem::remove_file_if_present(at).run(files)
}

#[must_use = "this effect does nothing until it is run"]
pub(in crate::loudness) fn prune_removed<Services: LoudnessServices>(
  root: &Path,
) -> impl Effect<(), io::Error, Services> {
  move |services: &mut Services| {
    let _guard = lock(root, services)?;
    let inventory = Inventory::read(root, services)?;

    inventory.prune(root, services.files())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(in crate::loudness) fn prune_old_revisions<Services: LoudnessServices>(
  root: &Path,
  removed: &BTreeSet<FileId>,
  retained: &BTreeSet<FileId>,
) -> impl Effect<(), io::Error, Services> {
  move |services: &mut Services| match removed.len() {
    0 => Ok(()),
    1.. => prune_named(root, removed, retained, services),
  }
}

fn prune_named<Services: LoudnessServices>(
  root: &Path,
  removed: &BTreeSet<FileId>,
  retained: &BTreeSet<FileId>,
  services: &mut Services,
) -> io::Result<()> {
  let _guard = lock(root, services)?;
  let inventory = Inventory::read(root, services)?;

  match inventory.coverage {
    Coverage::Complete => prune_orphans(root, removed, retained, &inventory, services),
    Coverage::Incomplete => Ok(()),
  }
}

fn prune_orphans<Services: LoudnessServices>(
  root: &Path,
  removed: &BTreeSet<FileId>,
  retained: &BTreeSet<FileId>,
  inventory: &Inventory,
  services: &mut Services,
) -> io::Result<()> {
  for id in removed
    .difference(retained)
    .reject(|id| inventory.files.contains(id))
  {
    remove_old_revision(root, *id, services.files())?;
  }

  Ok(())
}

enum OwnerCoverage {
  Shared,
  Orphaned,
}

impl From<bool> for OwnerCoverage {
  fn from(has_owner: bool) -> Self {
    match has_owner {
      true => Self::Shared,
      false => Self::Orphaned,
    }
  }
}
