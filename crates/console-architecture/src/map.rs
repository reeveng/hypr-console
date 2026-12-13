use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_manifest_engine::manifest::{Manifest, Section};
use console_manifest_engine::unapplied::Unapplied;
use console_repository::MARK;

use crate::drawing;
use crate::facts::{self, Fact};
use crate::units::Unit;

pub const FACTS: &str = "docs/architecture/facts.jsonl";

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
  console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::read_text(
    at,
  ))
  .map_err(|fault| Unread::Read(at.to_path_buf(), fault))
}

fn unit_files(at: &Path) -> Result<Vec<Unit>, Unread> {
  let listed = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(at),
  )
  .map_err(|fault| Unread::Read(at.to_path_buf(), fault))?;
  let mut units = Vec::new();

  for found in listed {
    let entry = found.map_err(|fault| Unread::Read(at.to_path_buf(), fault))?;
    let path = entry.path();
    let metadata = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::metadata(&path),
    ) {
      Ok(metadata) => metadata,
      Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => continue,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          return Err(Unread::Read(path, fault));
        }
      },
    };

    match RegularFile::from(metadata.is_file()) {
      RegularFile::Regular => {
        let name = entry
          .file_name()
          .into_string()
          .map_err(|_not_text| Unread::UnitName(path.clone()))?;
        let said = text(&path)?;

        units.push(Unit { name, text: said });
      }
      RegularFile::Other => {}
    }
  }

  units.sort();

  Ok(units)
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
