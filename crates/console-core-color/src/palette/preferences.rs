//! Strict interchange for color-theme. Local rendering can still recover
//! individual colors from a damaged file through ThemeSettings::read.

use super::{ColorRole, Theme, ThemeSettings};
use crate::Rgba;
use console_core_never::Never;
use console_core_schema::{Effect, Schema, Sentinel, unique_by_key};

pub struct ThemeSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidTheme {
  Base,
  Role,
  Duplicate,
  Color,
}

impl ThemeSettings {
  pub const SCHEMA: ThemeSchema = ThemeSchema;

  #[doc = "An absent file follows the desktop. An explicit Blossom file selects a preset."]
  pub const PORTABLE: Sentinel<ThemeSchema> = Sentinel {
    schema: Self::SCHEMA,
    none: "desktop",
  };
}

impl Schema for ThemeSchema {
  type Value = ThemeSettings;
  type Encoded = str;
  type Requirements = ();
  type Description = (&'static [Theme], &'static [ColorRole]);
  type Error = InvalidTheme;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok((&Theme::EVERY, &ColorRole::EVERY))
  }

  fn check(&self, value: &ThemeSettings) -> Result<(), InvalidTheme> {
    match value.base {
      Theme::Custom(color) => opaque(color)?,
      Theme::Blossom | Theme::Ocean | Theme::Forest | Theme::Slate => {}
    }

    for role in ColorRole::EVERY {
      let Ok(color) = value.color(role);
      color.map(opaque).transpose()?;
    }

    Ok(())
  }

  fn read(&self, text: &str, _: &mut ()) -> Result<ThemeSettings, InvalidTheme> {
    let mut lines = text.lines();
    let choice = lines.next().ok_or(InvalidTheme::Base)?;
    let Ok(named) = Theme::named(choice);
    let base = named.ok_or(InvalidTheme::Base)?;
    let mut settings = ThemeSettings::default();
    settings.base = base;

    for line in lines {
      let (role, color) = override_color(line)?;
      let Ok(previous) = settings.color(role);
      previous
        .is_none()
        .then_some(())
        .ok_or(InvalidTheme::Duplicate)?;
      let Ok(()) = settings.set_color(role, Some(color));
    }

    Ok(settings)
  }

  fn write(&self, value: &ThemeSettings, _: &mut ()) -> Result<String, InvalidTheme> {
    let Ok(text) = value.serialize();
    Ok(text)
  }
}

fn override_color(line: &str) -> Result<(ColorRole, Rgba), InvalidTheme> {
  let (key, digits) = line.split_once('=').ok_or(InvalidTheme::Role)?;
  let Ok(found) = unique_by_key(&ColorRole::EVERY, key, |role| {
    let Ok(name) = role.key();
    name
  })
  .run(&mut ());
  let role = found.copied().ok_or(InvalidTheme::Role)?;

  match digits.len() {
    6 => {}
    _ => return Err(InvalidTheme::Color),
  }

  let color = Rgba::of(digits).map_err(|_| InvalidTheme::Color)?;
  Ok((role, color))
}

fn opaque(color: Rgba) -> Result<(), InvalidTheme> {
  match color.alpha {
    Rgba::OPAQUE => Ok(()),
    _ => Err(InvalidTheme::Color),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::{Codec, laws};

  #[test]
  fn desktop_presets_custom_hues_and_each_override_round_trip() -> Result<(), InvalidTheme> {
    let portable = ThemeSettings::PORTABLE;
    assert_eq!(portable.decode("desktop"), Ok(None));
    assert_eq!(
      portable.decode("Blossom\n"),
      Ok(Some(ThemeSettings::default()))
    );
    let color = Rgba::of("112233").map_err(|_| InvalidTheme::Color)?;

    for name in ["Blossom", "Ocean", "Forest", "Slate", "#1a2B3c"] {
      let mut settings = ThemeSettings::SCHEMA.decode(name)?;

      for role in ColorRole::EVERY {
        let Ok(()) = settings.set_color(role, Some(color));
      }

      assert_eq!(laws::round_trip(&portable, &Some(settings)), Ok(()));
    }

    Ok(())
  }

  #[test]
  fn interchange_never_silently_discards_a_setting() {
    for text in [
      "",
      "unknown",
      "#xyz",
      "desktop\npink=112233",
      "Forest\nunknown=123456",
      "Forest\npink=abcdef\npink=123456",
      "Ocean\ntext=invalid",
      "Ocean\ntext",
    ] {
      assert!(
        matches!(ThemeSettings::PORTABLE.decode(text), Err(_invalid)),
        "{text}"
      );
    }

    let mut settings = ThemeSettings::default();
    settings.base = Theme::Custom(Rgba {
      red: 1,
      green: 2,
      blue: 3,
      alpha: 4,
    });
    assert_eq!(
      ThemeSettings::SCHEMA.encode(&settings),
      Err(InvalidTheme::Color)
    );
  }
}
