//! Write the current theme into the files other programs import.
//!
//! Console's own surfaces read `palette.sh` and apply `color-theme` on top of
//! it. Alacritty, GTK, Qt and the browser import spent files instead, and those
//! files were the Blossom spend until something wrote the worn colors into
//! them. `palette.sh` stays the Blossom base: rewriting it would make Slate
//! desaturate twice.
//!
//! Session changes write each user import independently. Only installation
//! writes system files. The login window shares the bounded, no-symlink
//! settings read for the desktop account.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::Stored;
use console_core_color::Short;
use console_core_color::palette::{ThemeSettings, WearingError};
use console_core_never::Never;
use console_device_locations::LocalPlaces;

use crate::configuration::Configuration;
use crate::palette::Palette;
use crate::region::{self, Body};
use crate::spend::{self, How, Written};
use crate::terminal::Terminal;

#[derive(Debug)]
pub enum ThemeSourceError {
  Unparsed(toml::de::Error),
  Color(Short),
  Theme(WearingError),
  Home,
}

impl std::fmt::Display for ThemeSourceError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ThemeSourceError::Unparsed(fault) => {
        write!(to, "theme/palette.toml does not parse: {fault}")
      }
      ThemeSourceError::Color(fault) => write!(to, "{fault}"),
      ThemeSourceError::Theme(inner) => write!(to, "{inner}"),
      ThemeSourceError::Home => write!(to, "HOME is unset, so there is no one to wear the theme"),
    }
  }
}

#[derive(Debug)]
pub enum WearError {
  Source(ThemeSourceError),
  Undeclared(PathBuf, std::io::Error),
  Read(PathBuf, std::io::Error),
  NoRegion(PathBuf),
  Writing(console_operating_system_atomic_writes::Unwritten),
}

impl std::fmt::Display for WearError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      WearError::Source(cause) => cause.fmt(to),
      WearError::Undeclared(at, fault) | WearError::Read(at, fault) => {
        write!(to, "{} could not be read: {fault}", at.display())
      }
      WearError::NoRegion(at) => write!(
        to,
        "{} has no single {}..{} to write into",
        at.display(),
        region::BEGIN,
        region::END
      ),
      WearError::Writing(inner) => write!(to, "{inner}"),
    }
  }
}

impl std::error::Error for WearError {}

impl From<Short> for WearError {
  fn from(fault: Short) -> Self {
    WearError::Source(ThemeSourceError::Color(fault))
  }
}

impl From<WearingError> for WearError {
  fn from(fault: WearingError) -> Self {
    WearError::Source(ThemeSourceError::Theme(fault))
  }
}

pub fn here() -> Result<(), WearError> {
  let home = match LocalPlaces::run(console_device_locations::home()) {
    Ok(Some(home)) => home,
    Ok(None) => return Err(WearError::Source(ThemeSourceError::Home)),
  };

  let worn = for_target(&home, spend::Target::Session)?;
  apply(worn)
}

pub fn onto(home: &Path, system: &Path) -> Result<(), WearError> {
  let worn = files(home, system)?;
  apply(worn)
}

fn apply(worn: Vec<Written>) -> Result<(), WearError> {
  let mut result = Ok(());

  for written in worn {
    result = result.and(write_one(&written));
  }

  result
}

pub fn expected(
  live: &str,
  tree: &[u8],
  home: &Path,
  system: &Path,
) -> Result<Option<Vec<u8>>, WearError> {
  let worn = files(home, system)?;
  let found = worn
    .into_iter()
    .find(|written| written.path == Path::new(live));

  match found {
    Some(written) => expected_body(&written, tree).map(Some),
    None => Ok(None),
  }
}

pub fn files(home: &Path, system: &Path) -> Result<Vec<Written>, WearError> {
  for_target(home, spend::Target::Installed(system))
}

fn for_target(home: &Path, target: spend::Target<'_>) -> Result<Vec<Written>, WearError> {
  let Ok(tree) = tree();
  let Ok(settings) = settings_in(home);
  let (palette, terminal) = worn_palette(&tree, &settings)?;
  spend::outputs(home, target, &palette, &terminal).map_err(WearError::from)
}

pub fn settings_in(home: &Path) -> Result<ThemeSettings, Never> {
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);
  let at = ours.join("color-theme");
  let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(&at));

  match stored {
    Stored::Text(written) => {
      let Ok(settings) = ThemeSettings::read(&written);

      Ok(settings)
    }
    Stored::Absent => Ok(ThemeSettings::default()),
    Stored::Failed(fault) => {
      console_core_logging::warn!("reading {}: {fault}", at.display());
      Ok(ThemeSettings::default())
    }
  }
}

fn tree() -> Result<PathBuf, Never> {
  Ok(
    match console_repository::LocalFiles::run(console_repository::root()) {
      Ok(root) => root,
      Err(_outside) => {
        let Ok(installed) = LocalFiles::run(console_repository::installed_root());
        installed.to_path_buf()
      }
    },
  )
}

fn worn_palette(tree: &Path, settings: &ThemeSettings) -> Result<(Palette, Terminal), WearError> {
  let declared = tree.join("theme/palette.toml");
  let held = LocalFiles::run(console_operating_system_atomic_writes::read_text(&declared));
  let text = held.map_err(|fault| WearError::Undeclared(declared, fault))?;
  let configuration: Configuration = toml::from_str(&text)
    .map_err(|fault| WearError::Source(ThemeSourceError::Unparsed(fault)))?;
  let palette = crate::palette::resolve(&configuration.color)?;
  let Ok(pairs) = palette.held();
  let base = pairs
    .iter()
    .map(|(name, color)| format!("{name}={color}"))
    .collect::<Vec<_>>()
    .join("\n");
  let colors = console_core_color::palette::with_theme(&base, settings)?;
  let Ok(worn) = palette_of(colors);
  let terminal = Terminal::of(&configuration, &worn)?;

  Ok((worn, terminal))
}

fn palette_of(colors: BTreeMap<String, String>) -> Result<Palette, Never> {
  Ok(colors.into_iter().collect())
}

fn expected_body(written: &Written, tree: &[u8]) -> Result<Vec<u8>, WearError> {
  match written.how {
    How::Whole => Ok(written.body.as_bytes().to_vec()),
    How::Region => {
      let held = std::str::from_utf8(tree).map_err(|_not_text| {
        WearError::Read(
          written.path.clone(),
          std::io::Error::other("the tree file is not text"),
        )
      })?;
      let Ok(spliced) = region::spliced(held, Body(&written.body));
      let body = match spliced {
        Some(body) => body,
        None => return Err(WearError::NoRegion(written.path.clone())),
      };

      Ok(body.into_bytes())
    }
  }
}

fn write_one(written: &Written) -> Result<(), WearError> {
  let body = match written.how {
    How::Whole => written.body.clone(),
    How::Region => {
      let region = region_body(written)?;

      match region {
        Some(body) => body,
        None => return Ok(()),
      }
    }
  };

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &written.path,
    body.as_bytes(),
  ))
  .map_err(WearError::Writing)
}

fn read_existing(path: &Path) -> Result<Option<String>, WearError> {
  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(path)) {
    Ok(held) => Ok(Some(held)),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(None),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        Err(WearError::Read(path.to_path_buf(), fault))
      }
    },
  }
}

fn region_body(written: &Written) -> Result<Option<String>, WearError> {
  let previous = read_existing(&written.path)?;
  let held = match previous {
    Some(held) => held,
    None => return Ok(None),
  };
  let Ok(spliced) = region::spliced(&held, Body(&written.body));

  match spliced {
    Some(body) => Ok(Some(body)),
    None => {
      console_core_logging::warn!(
        "{} has no palette region, so it keeps what it has",
        written.path.display()
      );

      Ok(None)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_color::palette::Theme;
  use std::error::Error;

  #[test]
  fn forest_night_is_not_blossom_night() -> Result<(), Box<dyn Error>> {
    let Ok(tree) = tree();
    let mut settings = ThemeSettings::default();
    settings.base = Theme::Forest;
    let (palette, _) = worn_palette(&tree, &settings)?;
    let night = palette.must("night")?;
    assert_ne!(night, "110b12");

    Ok(())
  }
}
