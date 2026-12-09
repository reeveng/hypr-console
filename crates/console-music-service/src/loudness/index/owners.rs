//! Associate reusable loudness measurements with the paths that use them.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use console_core_atomic_writes::{Reader, filesystem, open_lock_file, read_prefix};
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
  let Ok(url) = console_core_file_uniform_resource_locators::url(&source.path);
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
  let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid audio cache owner");
  let (url, after_path) = record.split_once('\n').ok_or_else(invalid)?;
  let (file_key, after_file) = after_path.split_once('\n').ok_or_else(invalid)?;
  let (fingerprint, measurement) = after_file.split_once('\n').ok_or_else(invalid)?;
  let Ok(decoded) = console_core_file_uniform_resource_locators::path(url);
  let path = decoded.filter(|at| at.is_absolute()).ok_or_else(invalid)?;
  let (device_text, inode_text) = file_key.split_once('-').ok_or_else(invalid)?;
  let device = device_text.parse().map_err(io::Error::other)?;
  let inode = inode_text.parse().map_err(io::Error::other)?;
  let audio = match fingerprint {
    "-" => None,
    _ => {
      let Ok(parsed) = AudioKey::parse(fingerprint);
      let key = parsed.ok_or_else(invalid)?;
      Some(key)
    }
  };

  Ok((
    Owner {
      path,
      file: FileId { device, inode },
      audio,
    },
    measurement,
  ))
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
    Ok((held, measurement)) => {
      match (held.path == source.path && held.file == source.file).then_some(measurement) {
        Some(payload) => cached(payload, stamp),
        None => Ok(None),
      }
    }
    Err(_invalid_owner) => Ok(None),
  }
}

struct Inventory {
  removed: Vec<(PathBuf, Owner)>,
  files: BTreeSet<FileId>,
  audio: BTreeSet<AudioKey>,
  coverage: Coverage,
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
    let entries = match filesystem::read_directory(root.join(DIRECTORY)).run(services.files()) {
      Ok(found) => found,
      Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
        Ordering::Equal => return Ok(inventory),
        Ordering::Less | Ordering::Greater => return Err(fault),
      },
    };

    for item in entries {
      let entry = item?;
      let name = entry.file_name();
      let spelling = match name.to_str() {
        Some(spelling) => spelling,
        None => continue,
      };
      let Ok(key) = AudioKey::parse(spelling);

      match key {
        Some(_record_name) => match inventory.add(entry.path(), services.files()) {
          Ok(()) => {}
          Err(fault) => {
            console_core_logging::debug!("could not check an audio cache owner: {fault}");
            inventory.coverage = Coverage::Incomplete;
          }
        },
        None => {}
      }
    }

    Ok(inventory)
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

    match presence {
      DiskPresence::Removed => self.removed.push((at, held)),
      DiskPresence::Retain => {
        let _previous = self.files.insert(held.file);

        match held.audio {
          Some(key) => {
            let _previous = self.audio.insert(key);
          }
          None => {}
        }
      }
    }

    Ok(())
  }

  fn prune(self, root: &Path, files: &mut impl filesystem::FileSystem) -> io::Result<()> {
    match self.coverage {
      Coverage::Complete => {}
      Coverage::Incomplete => return Ok(()),
    }

    for (at, held) in self.removed {
      let presence = disk_presence(&held.path, held.file.device).run(files)?;

      match presence {
        DiskPresence::Removed => {}
        DiskPresence::Retain => continue,
      }

      match OwnerCoverage::from(self.files.contains(&held.file)) {
        OwnerCoverage::Shared => {}
        OwnerCoverage::Orphaned => remove_old_revision(root, held.file, files)?,
      }

      match held.audio.filter(|key| !self.audio.contains(key)) {
        Some(key) => remove(&root.join("encoded-v1").join(key), files)?,
        None => {}
      }

      remove(&at, files)?;
    }

    Ok(())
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
  match filesystem::remove_file(at).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

#[must_use]
pub(in crate::loudness) fn prune_removed<Services: LoudnessServices>(
  root: &Path,
) -> impl Effect<(), io::Error, Services> {
  move |services: &mut Services| {
    let _guard = lock(root, services)?;
    let inventory = Inventory::read(root, services)?;

    inventory.prune(root, services.files())
  }
}

#[must_use]
pub(in crate::loudness) fn prune_old_revisions<Services: LoudnessServices>(
  root: &Path,
  removed: &BTreeSet<FileId>,
  retained: &BTreeSet<FileId>,
) -> impl Effect<(), io::Error, Services> {
  move |services: &mut Services| {
    match removed.len() {
      0 => return Ok(()),
      1.. => {}
    }

    let _guard = lock(root, services)?;
    let inventory = Inventory::read(root, services)?;

    match inventory.coverage {
      Coverage::Complete => {}
      Coverage::Incomplete => return Ok(()),
    }

    for id in removed
      .difference(retained)
      .filter(|id| !inventory.files.contains(id))
    {
      remove_old_revision(root, *id, services.files())?;
    }

    Ok(())
  }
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
