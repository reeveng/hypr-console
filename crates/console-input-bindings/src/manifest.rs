//! The shared, read-only shortcut list published by an application for the guide.
//! File names are single components. Fields cannot supply separators or controls.

use console_core_never::Never;
use console_core_schema::Text;
use std::path::Path;

pub const MAX_BYTES: u32 = 8192;
pub const MAX_ROWS: u32 = 64;

pub struct ManifestName(String);

impl AsRef<Path> for ManifestName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

struct InvalidName;

struct InvalidField;

const APPLICATION: Text<InvalidName> = Text(|name| match (name.len(), name.as_bytes().first()) {
  (_, Some(b'.')) => Err(InvalidName),
  (1..=128, Some(_)) => name.bytes().try_for_each(|byte| match byte {
    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => Ok(()),
    _ => Err(InvalidName),
  }),
  _ => Err(InvalidName),
});

const BUTTON: Text<InvalidField> = Text(|text| match text.len() {
  1..=48 => printable(text),
  _ => Err(InvalidField),
});

const LABEL: Text<InvalidField> = Text(|text| match text.len() {
  1..=128 => printable(text),
  _ => Err(InvalidField),
});

fn printable(text: &str) -> Result<(), InvalidField> {
  match text.find(char::is_control) {
    Some(_) => Err(InvalidField),
    None => Ok(()),
  }
}

pub fn file_name(name: &str) -> Result<Option<ManifestName>, Never> {
  Ok(match APPLICATION.validate_str(name) {
    Ok(stem) => Some(ManifestName(format!("{stem}.tsv"))),
    Err(InvalidName) => None,
  })
}

fn fields<'a>(pair: (&'a str, &'a str)) -> Result<(&'a str, &'a str), InvalidField> {
  let button = BUTTON.validate_str(pair.0)?;
  let label = LABEL.validate_str(pair.1)?;

  Ok((button, label))
}

pub fn row(text: &str) -> Result<Option<(&str, &str)>, Never> {
  let pair = match text.split_once('\t') {
    Some(pair) => pair,
    None => return Ok(None),
  };

  Ok(match fields(pair) {
    Ok(checked) => Some(checked),
    Err(InvalidField) => None,
  })
}

pub fn line(chord: crate::Binding, label: &str) -> Result<Option<String>, Never> {
  let mut words = chord.held;
  words.push(chord.pressed);
  let button = words.join(" + ");

  Ok(match fields((&button, label)) {
    Ok((keys, action)) => Some(format!("{keys}\t{action}")),
    Err(InvalidField) => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{Binding, Input};

  #[test]
  fn both_directions_enforce_the_same_byte_limits_and_reject_control_characters() {
    let Ok(chord) = Binding::chord(Input::Keyboard, &["ctrl"], "k");
    let limit = "é".repeat(64);

    assert_eq!(
      line(chord.clone(), &limit),
      Ok(Some(format!("ctrl + k\t{limit}")))
    );
    assert_eq!(
      row(&format!("ctrl + k\t{limit}")),
      Ok(Some(("ctrl + k", limit.as_str())))
    );

    for label in [
      "",
      "Find\tMore",
      "Find\nNext",
      "Find\u{85}",
      &format!("{limit}x"),
    ] {
      assert_eq!(line(chord.clone(), label), Ok(None));
      assert_eq!(row(&format!("ctrl + k\t{label}")), Ok(None));
    }
  }
}
