//! Parse a palette, apply a theme, and extract the colors a surface needs.

use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

use console_core_never::Never;

use crate::{Oklch, Rgba};

mod theme;
mod preferences;
pub use preferences::{InvalidTheme, ThemeSchema};
pub use theme::{Appearance, ColorRole, ColorScheme, Overrides, Theme, ThemeSettings};

pub fn read(said: &str) -> Result<BTreeMap<String, String>, Never> {
  Ok(
    said
      .lines()
      .flat_map(|line| line.trim_end().split_once('='))
      .reject(|(name, _)| match *name {
        "" => true,
        _ => !name.chars().all(|letter| match letter {
          '_' => true,
          _ => letter.is_alphanumeric(),
        }),
      })
      .reject(|(_, color)| match color.len() {
        6 => !color.bytes().all(|letter| letter.is_ascii_hexdigit()),
        _ => true,
      })
      .map(|(name, color)| (name.to_string(), color.to_lowercase()))
      .collect(),
  )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteError {
  Absent(&'static str),
  Invalid { color: &'static str, value: String },
}

impl std::fmt::Display for PaletteError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      PaletteError::Absent(color) => {
        write!(to, "the palette this desktop spends has no {color}")
      }
      PaletteError::Invalid { color, value } => {
        write!(
          to,
          "the palette spends {color} as {value}, which is not a color"
        )
      }
    }
  }
}

impl std::error::Error for PaletteError {}

#[derive(Debug)]
pub enum WearingError {
  UnsupportedInstallation,
  Lost(std::io::Error),
  Unread { at: PathBuf, why: std::io::Error },
  Palette(PaletteError),
  Theme(crate::Short),
}

impl std::fmt::Display for WearingError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      WearingError::UnsupportedInstallation => {
        write!(to, "this host has no Console palette installation")
      }
      WearingError::Lost(why) => write!(to, "this program cannot find itself: {why}"),
      WearingError::Unread { at, why } => write!(to, "no palette at {}: {why}", at.display()),
      WearingError::Palette(why) => write!(to, "{why}"),
      WearingError::Theme(why) => write!(to, "{why}"),
    }
  }
}

impl std::error::Error for WearingError {}

impl From<PaletteError> for WearingError {
  fn from(why: PaletteError) -> WearingError {
    WearingError::Palette(why)
  }
}

pub fn with_theme(
  base: &str,
  theme: &ThemeSettings,
) -> Result<BTreeMap<String, String>, WearingError> {
  let Ok(mut spent) = read(base);
  theme.apply(&mut spent).map_err(WearingError::Theme)?;

  Ok(spent)
}

pub const SPENDS: [&str; 7] = ["panel", "text", "edge", "soft", "coral", "ground", "fill"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wearing {
  pub panel: Oklch,
  pub text: Oklch,
  pub edge: Oklch,
  pub soft: Oklch,
  pub coral: Oklch,
  pub ground: Oklch,
  pub fill: Oklch,
  pub night: Oklch,
  pub pink: Oklch,
}

impl Wearing {
  pub fn out_of(spent: &BTreeMap<String, String>) -> Result<Wearing, PaletteError> {
    let (panel, text, edge, soft, coral) = leading_colors(spent)?;
    let (ground, fill, night, pink) = trailing_colors(spent)?;

    Ok(Wearing {
      panel,
      text,
      edge,
      soft,
      coral,
      ground,
      fill,
      night,
      pink,
    })
  }

  pub fn from_base(base: &str, theme: &ThemeSettings) -> Result<Wearing, WearingError> {
    let spent = with_theme(base, theme)?;

    Self::out_of(&spent).map_err(WearingError::Palette)
  }
}

fn leading_colors(
  spent: &BTreeMap<String, String>,
) -> Result<(Oklch, Oklch, Oklch, Oklch, Oklch), PaletteError> {
  let panel = find_color(spent, "panel")?;
  let text = find_color(spent, "text")?;
  let edge = find_color(spent, "edge")?;
  let soft = find_color(spent, "soft")?;
  let coral = find_color(spent, "coral")?;

  Ok((panel, text, edge, soft, coral))
}

fn trailing_colors(
  spent: &BTreeMap<String, String>,
) -> Result<(Oklch, Oklch, Oklch, Oklch), PaletteError> {
  let ground = find_color(spent, "ground")?;
  let fill = find_color(spent, "fill")?;
  let night = find_color(spent, "night")?;
  let pink = find_color(spent, "pink")?;

  Ok((ground, fill, night, pink))
}

pub fn find_color(
  spent: &BTreeMap<String, String>,
  what: &'static str,
) -> Result<Oklch, PaletteError> {
  let said = match spent.get(what) {
    Some(said) => said,
    None => return Err(PaletteError::Absent(what)),
  };
  let channels = Rgba::of(said).map_err(|_| PaletteError::Invalid {
    color: what,
    value: said.clone(),
  })?;
  let Ok(oklch) = Oklch::of(channels);

  Ok(oklch)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_color_is_a_word_and_six_digits() {
    let Ok(found) = read("pink=FF7BAC\nnight=191724\nsomething=else\n# ground=000000\n");

    assert_eq!(found.get("pink").map(String::as_str), Some("ff7bac"));
    assert_eq!(found.get("night").map(String::as_str), Some("191724"));
    assert!(!found.contains_key("something"), "that is not a color");
  }

  #[test]
  fn what_has_been_commented_out_is_not_a_color() {
    let Ok(found) = read("# pink=ff7bac\n");

    assert!(found.is_empty());
  }

  #[test]
  fn nothing_in_an_empty_file_is_a_color() {
    let Ok(found) = read("");

    assert!(found.is_empty());
  }
}
