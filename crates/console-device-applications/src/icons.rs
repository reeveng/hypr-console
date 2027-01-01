//! Where an icon named in a .desktop file is actually kept.
//!
//! Guessing the path does not work: icons sit under apps, devices or
//! preferences depending on what they are, in whatever sizes the theme happened
//! to ship, and a dark theme inherits most of its icons from the light one it
//! is built from.
//!
//! So the whole tree is indexed once and the answer kept. Walking it takes
//! about a second, which is a second too long to spend every time the menu
//! opens, and installing something is the only thing that changes the answer.

use console_core_arithmetic::{SignedValue, WithinLimitsSubtract};
use std::collections::{BTreeMap, btree_map::Entry};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, filesystem};
use console_operating_system_directory_listing::{self, Descend};
use console_core_never::Never;
use console_core_number_conversion::fitted;

use crate::DesktopFiles;

pub const THEMES: [&str; 5] = [
  "Papirus-Dark",
  "Papirus",
  "hicolor",
  "breeze-dark",
  "breeze",
];

const WHEN_NO_SIZE_IS_SAID: &str = "48";

pub const WANTED: i64 = 64;

pub const SMALLEST: i64 = 24;

pub const PLACEHOLDER: &str = "/usr/share/icons/console-placeholder.svg";

type Score = (u32, u8, i64);

type Best = (Score, String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon<'a> {
  pub theme: &'a str,
  pub size: &'a str,
  pub suffix: &'a str,
}

pub fn rank(icon: Icon<'_>) -> Result<Option<Score>, Never> {
  let Icon {
    theme,
    size,
    suffix,
  } = icon;
  let Ok(theme_2) = rank_theme(theme);

  let said = digits(size)?;

  let pixels = match (size, said) {
    ("scalable", _) => WANTED,
    (_, Some(pixels)) => pixels,
    (_, None) => return Ok(None),
  };

  rank_with_pixels(suffix, theme_2, pixels)
}

fn rank_theme(theme: &str) -> Result<u32, Never> {
  let Ok(behind_every_theme_we_know) = fitted::<_, u32>(THEMES.len());
  Ok(match (0..).zip(THEMES).find(|(_, known)| *known == theme) {
    Some((at, _)) => at,
    None => behind_every_theme_we_know,
  })
}

fn rank_with_pixels(suffix: &str, theme_2: u32, pixels: i64) -> Result<Option<Score>, Never> {
  match pixels.cmp(&SMALLEST) {
    std::cmp::Ordering::Less => return Ok(None),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
  }

  let drawn = u8::from(suffix != "svg");

  Ok(Some((
    theme_2,
    drawn,
    pixels
      .within_limits_subtract(WANTED)
      .within_limits_absolute_value(),
  )))
}

fn digits(said: &str) -> Result<Option<i64>, Never> {
  let front: String = said.chars().take_while(char::is_ascii_digit).collect();

  let number = match front.parse() {
    Ok(number) => number,
    Err(_not_a_number) => return Ok(None),
  };

  Ok(Some(number))
}

pub fn said_size(parts: &[String]) -> Result<String, Never> {
  let found = parts
    .iter()
    .take(3)
    .skip(1)
    .find(|part| match part.as_str() {
      "scalable" => true,
      _ => part.starts_with(|first: char| first.is_ascii_digit()),
    });

  Ok(match found {
    Some(said) => said.clone(),
    None => WHEN_NO_SIZE_IS_SAID.to_string(),
  })
}

pub fn serialize(index: &BTreeMap<String, String>) -> Result<String, Never> {
  Ok(
    index
      .iter()
      .map(|(name, path)| format!("{name}\t{path}\n"))
      .collect(),
  )
}

pub fn read(said: &str) -> Result<BTreeMap<String, String>, Never> {
  Ok(
    said
      .lines()
      .flat_map(|line| line.split_once('\t'))
      .map(|(name, path)| (name.to_string(), path.to_string()))
      .collect(),
  )
}

fn icon_directory(root: &Path, path: &Path) -> Result<Option<Vec<String>>, Never> {
  let holding = path.parent().map_or(root, |parent| parent);
  let inside = match holding.strip_prefix(root) {
    Ok(relative) => relative,
    Err(_outside_the_folder) => return Ok(None),
  };
  Ok(Some(
    inside
      .components()
      .flat_map(|part| part.as_os_str().to_str().map(str::to_owned))
      .collect(),
  ))
}

fn index_entry(root: &Path, path: &Path) -> Result<Option<(String, Best)>, Never> {
  let (written, suffix, stem) = match (
    path.to_str(),
    path.extension().and_then(OsStr::to_str),
    path.file_stem().and_then(OsStr::to_str),
  ) {
    (Some(text), Some(kind @ ("png" | "svg" | "xpm")), Some(name)) => (text, kind, name),
    _ => return Ok(None),
  };
  let Ok(directory) = icon_directory(root, path);
  let parts = match directory {
    Some(components) => components,
    None => return Ok(None),
  };

  let theme = parts.first().map_or("", String::as_str);
  let Ok(size) = said_size(&parts);

  let Ok(score) = rank(Icon {
    theme,
    size: &size,
    suffix,
  });

  Ok(score.map(|value| (stem.to_owned(), (value, written.to_owned()))))
}

#[must_use = "this effect does nothing until it is run"]
pub fn built<Dependency: DesktopFiles>(
  roots: &[PathBuf],
) -> impl Effect<BTreeMap<String, String>, Never, Dependency> {
  move |desktop_files: &mut Dependency| build_with(roots, desktop_files)
}

fn build_with(
  roots: &[PathBuf],
  desktop_files: &mut impl DesktopFiles,
) -> Result<BTreeMap<String, String>, Never> {
  let mut best: BTreeMap<String, Best> = BTreeMap::new();

  for root in roots {
    let under = under(root, desktop_files)?;

    let Ok(()) = build_root(&mut best, root, &under);
  }

  Ok(
    best
      .into_iter()
      .map(|(name, (_, path))| (name, path))
      .collect(),
  )
}

fn build_root(
  best: &mut BTreeMap<String, ((u32, u8, i64), String)>,
  root: &PathBuf,
  under: &[PathBuf],
) -> Result<(), Never> {
  let found = under.into_iter().flat_map(|path| {
    let Ok(indexed) = index_entry(root, &path);

    indexed
  });

  for (stem, (score, at)) in found {
    match best.entry(stem) {
      Entry::Vacant(slot) => {
        slot.insert((score, at));
      }
      Entry::Occupied(mut slot) => match score.cmp(&slot.get().0) {
        std::cmp::Ordering::Less => {
          slot.insert((score, at));
        }
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
      },
    }
  }

  Ok(())
}

fn under(root: &Path, desktop_files: &mut impl DesktopFiles) -> Result<Vec<PathBuf>, Never> {
  let (files, mut directories) = desktop_files.files_and_directories();
  let Ok(listing) =
    console_operating_system_directory_listing::recursive(root, |_| Descend::Into).run(&mut directories);

  let mut found = Vec::new();

  for path in listing.flat_map(Result::ok) {
    match filesystem::metadata(&path).run(files) {
      Ok(metadata) => found.extend(metadata.is_file().then_some(path)),
      Err(_file_no_longer_available) => continue,
    }
  }

  Ok(found)
}

pub fn steam_appid(name: &str) -> Result<Option<&str>, Never> {
  let rest = match name.strip_prefix("steam_icon_") {
    Some(rest) => rest,
    None => return Ok(None),
  };

  Ok(
    rest
      .as_bytes()
      .first()
      .is_some_and(|_| rest.chars().all(|letter| letter.is_ascii_digit()))
      .then_some(rest),
  )
}

pub(crate) struct SteamAppId<'a>(&'a str);

impl SteamAppId<'_> {
  pub(crate) fn from_icon(name: &str) -> Result<Option<SteamAppId<'_>>, Never> {
    let Ok(id) = steam_appid(name);

    Ok(id.map(SteamAppId))
  }
}

impl AsRef<Path> for SteamAppId<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

pub const FALLBACKS: [&str; 3] = ["library_600x900.jpg", "logo.png", "library_header.jpg"];

pub const UNPICTURED: &str = "application-x-executable";

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn parts(said: &str) -> Result<Vec<String>, Never> {
    Ok(said.split('/').map(str::to_string).collect())
  }

  fn ranked(icon: Icon<'_>) -> Result<Score, Box<dyn Error>> {
    let Ok(rank) = rank(icon);
    let score = rank.ok_or("an icon worth nothing")?;

    Ok(score)
  }

  #[test]
  fn the_theme_this_machine_is_dressed_in_wins() -> Result<(), Box<dyn Error>> {
    let papirus = ranked(Icon {
      theme: "Papirus-Dark",
      size: "64",
      suffix: "svg",
    })?;
    let breeze = ranked(Icon {
      theme: "breeze",
      size: "64",
      suffix: "svg",
    })?;

    assert!(papirus < breeze);

    Ok(())
  }

  #[test]
  fn something_drawn_beats_something_pixelated() -> Result<(), Box<dyn Error>> {
    let drawn = ranked(Icon {
      theme: "hicolor",
      size: "64",
      suffix: "svg",
    })?;
    let pixelated = ranked(Icon {
      theme: "hicolor",
      size: "64",
      suffix: "png",
    })?;

    assert!(drawn < pixelated);

    Ok(())
  }

  #[test]
  fn the_nearest_to_the_size_a_row_is_wins() -> Result<(), Box<dyn Error>> {
    let sixty_four = ranked(Icon {
      theme: "hicolor",
      size: "64",
      suffix: "png",
    })?;
    check_sixty_four(sixty_four)
  }

  #[cfg(test)]
  fn check_sixty_four(sixty_four: (u32, u8, i64)) -> Result<(), Box<dyn Error>> {
    let one_twenty_eight = ranked(Icon {
      theme: "hicolor",
      size: "128",
      suffix: "png",
    })?;
    let forty_eight = ranked(Icon {
      theme: "hicolor",
      size: "48",
      suffix: "png",
    })?;
    let two_fifty_six = ranked(Icon {
      theme: "hicolor",
      size: "256",
      suffix: "png",
    })?;
    let scalable = ranked(Icon {
      theme: "hicolor",
      size: "scalable",
      suffix: "svg",
    })?;
    let drawn = ranked(Icon {
      theme: "hicolor",
      size: "64",
      suffix: "svg",
    })?;

    assert!(sixty_four < one_twenty_eight);
    assert!(forty_eight < two_fifty_six);
    assert_eq!(scalable, drawn);

    Ok(())
  }

  #[test]
  fn something_too_small_or_saying_nothing_is_no_use() {
    let tiny = Icon {
      theme: "hicolor",
      size: "16",
      suffix: "png",
    };
    let unsaid = Icon {
      theme: "hicolor",
      size: "symbolic",
      suffix: "svg",
    };

    assert_eq!(rank(tiny), Ok(None));
    assert_eq!(rank(unsaid), Ok(None));
  }

  #[test]
  fn whichever_part_of_the_path_looks_like_a_size_is_the_size() {
    for (path, size) in [
      ("Papirus/64x64/apps", "64x64"),
      ("hicolor/apps/48x48", "48x48"),
      ("hicolor/scalable/apps", "scalable"),
      ("pixmaps", "48"),
    ] {
      let Ok(parts) = parts(path);

      assert_eq!(said_size(&parts), Ok(size.to_string()), "{path}");
    }
  }

  #[test]
  fn what_is_written_is_what_is_read() {
    let said = "firefox\t/usr/share/icons/Papirus/64x64/apps/firefox.svg\n";

    let Ok(index) = read(said);

    assert_eq!(serialize(&index), Ok(said.to_string()));
  }

  #[test]
  fn an_icon_without_a_utf8_path_cannot_be_saved_in_the_index() {
    use std::os::unix::ffi::OsStrExt;

    let path = Path::new(OsStr::from_bytes(b"/icons/hicolor/64/apps/\xff.png"));
    let indexed = index_entry(Path::new("/icons"), path);

    assert_eq!(indexed, Ok(None));
  }

  #[test]
  fn a_steam_icon_is_named_by_the_game_it_is_for() {
    assert_eq!(steam_appid("steam_icon_620"), Ok(Some("620")));
    assert_eq!(steam_appid("firefox"), Ok(None));
    assert_eq!(steam_appid("steam_icon_"), Ok(None));
  }
}
