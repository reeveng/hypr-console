//! Portable projections of the color-theme and sky.toml choices. Neither
//! schema accepts a path, scene, URL, source table or executable.
use super::invalid;
use console_core_color::palette::ThemeSettings;
use console_core_never::Never;
use console_core_schema::{Codec, Schema, Text};
use std::io;

pub fn theme(text: &str) -> io::Result<Option<ThemeSettings>> {
  let schema = ThemeSettings::PORTABLE;
  let choice = schema
    .decode(text)
    .map_err(|_| invalid("invalid theme or color overrides"))?;
  let canonical = schema
    .encode(&choice)
    .map_err(|_| invalid("unrepresentable theme"))?;
  match canonical == text {
    true => Ok(choice),
    false => Err(invalid("noncanonical theme")),
  }
}

const SKY: &str = include_str!("../../../../../../theme/sky.toml");
const FOLLOW: &str = "follow";

pub const WALLPAPER: Text<io::Error> = Text(|name| {
  if name == FOLLOW {
    return Ok(());
  }
  let safe = name
    .bytes()
    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
  let shipped = SKY.lines().any(|line| {
    line
      .strip_prefix("name = \"")
      .and_then(|value| value.strip_suffix('"'))
      == Some(name)
  });
  if !safe || !shipped {
    return Err(invalid("unknown built-in wallpaper"));
  }
  Ok(())
});

/// Accept only the two-line subset written by Wanted::serialize. A scene,
/// custom asset, or unrecognized local format is omitted from a checkpoint.
pub struct Selection;

impl Schema for Selection {
  type Value = String;
  type Encoded = str;
  type Requirements = ();
  type Description = ();
  type Error = io::Error;

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, name: &String) -> io::Result<()> {
    WALLPAPER.check(name)
  }

  fn read(&self, text: &str, _: &mut ()) -> io::Result<String> {
    let mut lines = text.lines();
    let follow = lines.next();
    let picture = lines
      .next()
      .and_then(|line| line.strip_prefix("picture = \""))
      .and_then(|name| name.strip_suffix('"'));
    match (follow, picture, lines.next()) {
      (Some("follow = true"), Some(_), None) => Ok(FOLLOW.to_owned()),
      (Some("follow = false"), Some(name), None) if name != FOLLOW => Ok(name.to_owned()),
      _ => Err(invalid("no portable wallpaper selection")),
    }
  }

  fn write(&self, name: &String, _: &mut ()) -> io::Result<String> {
    match name.as_str() {
      FOLLOW => Ok("follow = true\npicture = \"\"\n".to_owned()),
      picture => Ok(format!("follow = false\npicture = \"{picture}\"\n")),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_schema::laws;

  #[test]
  fn themes_only_contain_the_base_and_explicit_color_overrides() -> io::Result<()> {
    for text in [
      "desktop",
      "Blossom\n",
      "Forest\n",
      "Ocean\n",
      "Slate\n",
      "#123456\n",
    ] {
      let theme = theme(text)?;
      assert!(laws::round_trip(&ThemeSettings::PORTABLE, &theme).is_ok());
    }
    for text in [
      "",
      "private\n",
      "Forest\nkey=private\n",
      "Ocean\nfill=private\n",
    ] {
      assert!(theme(text).is_err());
    }
    Ok(())
  }

  #[test]
  fn only_the_shipped_pictures_or_follow_mode_can_cross() -> io::Result<()> {
    let names = SKY
      .lines()
      .flat_map(|line| line.strip_prefix("name = \""))
      .flat_map(|name| name.strip_suffix('"'));
    for name in names.chain([FOLLOW]) {
      let value = WALLPAPER.decode(name)?;
      assert!(laws::round_trip(&Selection, &value).is_ok());
    }
    for name in [
      "",
      "private",
      "../terrarium",
      "/home/picture",
      "https://example.invalid",
      "lazy-river\nscene=private",
    ] {
      assert!(WALLPAPER.decode(name).is_err());
      assert!(Selection.encode(&name.to_owned()).is_err());
    }
    let scene = "follow = false\npicture = \"lazy-river\"\nscene = \"private\"\n";
    assert!(Selection.decode(scene).is_err());
    assert_eq!(
      Selection.decode("follow = true\npicture = \"private\"\n")?,
      FOLLOW
    );
    Ok(())
  }
}
