use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::DirectoryEntry;
use console_core_never::Never;
use console_manifest_records::manifest::{Manifest, Section};
use console_manifest_records::unapplied::Unapplied;
use console_repository::MARK;

use crate::facts::{self, Fact};
use crate::units::Unit;
use crate::{FACTS, drawing};

pub const MAP: &str = "docs/architecture/map.dot";

pub const PAGE: &str = "docs/architecture/map.html";

pub const UNITS: &str = "files/etc/systemd/user";

#[derive(Debug)]
pub enum Unread {
  Read(PathBuf, std::io::Error),
  UnitName(PathBuf),
  Facts(facts::Unread),
  Manifest(Unapplied),
}

impl std::fmt::Display for Unread {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unread::Read(at, fault) => write!(to, "{}: {fault}", at.display()),
      Unread::UnitName(at) => write!(to, "unit filename at {at:?} is not UTF-8"),
      Unread::Facts(fault) => write!(to, "{FACTS}: {fault}"),
      Unread::Manifest(fault) => write!(to, "{MARK}: {fault}"),
    }
  }
}

impl std::error::Error for Unread {}

impl From<facts::Unread> for Unread {
  fn from(fault: facts::Unread) -> Self {
    Unread::Facts(fault)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Architecture {
  pub facts: Vec<Fact>,
  pub enabled: Vec<String>,
  pub units: Vec<Unit>,
}

fn text(at: &Path) -> Result<String, Unread> {
  console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(
    at,
  ))
  .map_err(|fault| Unread::Read(at.to_path_buf(), fault))
}

fn unit_files(at: &Path) -> Result<Vec<Unit>, Unread> {
  let listed = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(at),
  )
  .map_err(|fault| Unread::Read(at.to_path_buf(), fault))?;
  let mut units = Vec::new();

  for found in listed {
    take_unit(&mut units, at, found)?;
  }

  units.sort();

  Ok(units)
}

fn take_unit(
  units: &mut Vec<Unit>,
  at: &Path,
  found: Result<DirectoryEntry, std::io::Error>,
) -> Result<(), Unread> {
  let entry = found.map_err(|fault| Unread::Read(at.to_path_buf(), fault))?;
  let path = entry.path();
  let seen = metadata_of(&path)?;

  match seen {
    Seen::Found(metadata) => keep_if_file(units, entry, path, metadata),
    Seen::Missing => Ok(()),
  }
}

enum Seen {
  Found(std::fs::Metadata),
  Missing,
}

fn metadata_of(path: &Path) -> Result<Seen, Unread> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(path),
  ) {
    Ok(metadata) => Ok(Seen::Found(metadata)),
    Err(fault) => missing_or_fault(path, fault),
  }
}

fn missing_or_fault(path: &Path, fault: std::io::Error) -> Result<Seen, Unread> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(Seen::Missing),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
      Err(Unread::Read(path.to_path_buf(), fault))
    }
  }
}

fn keep_if_file(
  units: &mut Vec<Unit>,
  entry: DirectoryEntry,
  path: PathBuf,
  metadata: std::fs::Metadata,
) -> Result<(), Unread> {
  match RegularFile::from(metadata.is_file()) {
    RegularFile::Regular => keep_unit(units, entry, path),
    RegularFile::Other => Ok(()),
  }
}

fn keep_unit(units: &mut Vec<Unit>, entry: DirectoryEntry, path: PathBuf) -> Result<(), Unread> {
  let name = entry
    .file_name()
    .into_string()
    .map_err(|_not_text| Unread::UnitName(path.clone()))?;
  let said = text(&path)?;

  units.push(Unit { name, text: said });

  Ok(())
}

impl Architecture {
  pub fn read(root: &Path) -> Result<Self, Unread> {
    let said = text(&root.join(FACTS))?;
    let facts = facts::read(&said)?;
    let manifest = text(&root.join(MARK))?;
    let manifest_2 = Manifest::read(&manifest).map_err(Unread::Manifest)?;
    let units = unit_files(&root.join(UNITS))?;
    let Ok(enabled) = manifest_2.of(Section::Services);
    let enabled_2 = enabled.to_vec();

    Ok(Architecture {
      facts,
      enabled: enabled_2,
      units,
    })
  }

  pub fn render(&self) -> Result<String, Never> {
    drawing::draw(self)
  }

  pub fn page(&self) -> Result<String, serde_json::Error> {
    drawing::page(self)
  }
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
