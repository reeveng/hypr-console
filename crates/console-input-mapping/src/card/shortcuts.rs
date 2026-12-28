//! A focused application can publish a session-local list of key and label
//! pairs. These are plain text reference rows. Nothing here creates a binding.

use std::path::Path;

use console_button_guide::guide::{Line, Section};
use console_compositor::{ActiveWindow, LocalCompositor, ask};
use console_core_atomic_writes::{LocalFiles, read_bounded_text};
use console_core_never::Never;
use console_core_places::{LocalPlaces, application_runtime};

pub(super) fn focused() -> Result<Option<Section>, Never> {
  let window = match LocalCompositor::run(ask(ActiveWindow)) {
    Ok(Some(found)) => found,
    Ok(None) => return Ok(None),
    Err(_unavailable) => return Ok(None),
  };
  let Ok(selected) = manifest(&window.first_class);

  match selected {
    Some(file) => file.read(),
    None => Ok(None),
  }
}

struct Manifest<'a> {
  name: &'a str,
  file: String,
}

impl AsRef<Path> for Manifest<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(&self.file)
  }
}

impl Manifest<'_> {
  fn read(&self) -> Result<Option<Section>, Never> {
    let Ok(runtime) = LocalPlaces::run(application_runtime());
    let directory = match runtime {
      Some(at) => at,
      None => return Ok(None),
    };
    let at = directory.join("shortcuts").join(self);

    match LocalFiles::run(read_bounded_text(&at, 8192)) {
      Ok(text) => self.section(&text),
      Err(_unavailable) => Ok(None),
    }
  }

  fn section(&self, text: &str) -> Result<Option<Section>, Never> {
    let mut lines = Vec::new();

    for row in text.lines().take(64) {
      let Ok(parsed) = shortcut(row);

      match parsed {
        Some(line) => lines.push(line),
        None => return Ok(None),
      }
    }

    Ok((!lines.is_empty()).then(|| Section {
      title: format!("Shortcuts for {}", self.name),
      lines,
    }))
  }
}

fn shortcut(row: &str) -> Result<Option<Line>, Never> {
  let (button, does) = match row.split_once('\t') {
    Some(pair) => pair,
    None => return Ok(None),
  };
  let controls = button.contains(char::is_control) || does.contains(char::is_control);

  Ok(match (button.len(), does.len(), controls) {
    (1..=48, 1..=128, false) => Some(Line {
      button: button.to_string(),
      does: does.to_string(),
    }),
    _invalid => None,
  })
}

fn manifest(name: &str) -> Result<Option<Manifest<'_>>, Never> {
  let safe = (1..=128).contains(&name.len())
    && !name.starts_with('.')
    && name
      .bytes()
      .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_'));

  Ok(safe.then(|| Manifest {
    name,
    file: format!("{name}.tsv"),
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_malformed_row_invalidates_the_entire_section() -> Result<(), &'static str> {
    let Ok(selected) = manifest("app");
    let file = selected.ok_or("missing manifest")?;

    for row in [
      "no tab",
      "\tmissing",
      "A\t",
      "A\tword\textra",
      "A\tline\rbreak",
    ] {
      assert_eq!(file.section(&format!("B\tBack\n{row}")), Ok(None));
    }

    assert_eq!(file.section(""), Ok(None));
    Ok(())
  }

  #[test]
  fn an_application_cannot_select_an_arbitrary_path_or_inject_controls()
  -> Result<(), &'static str> {
    for name in [
      "../other",
      "/absolute",
      "",
      ".",
      "..",
      ".hidden",
      "a/b",
      &"a".repeat(129),
    ] {
      assert!(matches!(manifest(name), Ok(None)));
    }

    assert!(matches!(manifest(&"a".repeat(128)), Ok(Some(_))));
    let Ok(selected) = manifest("example.app");
    let file = selected.ok_or("missing manifest")?;
    assert_eq!(file.as_ref(), Path::new("example.app.tsv"));
    let Ok(invalid) = file.section("Esc\tback\u{1b}");
    assert_eq!(invalid, None);
    let Ok(rows) = file.section("Ctrl + F\tFind\nEsc\tGo back\n");
    let guide = rows.ok_or("missing shortcuts")?;
    assert_eq!(guide.title, "Shortcuts for example.app");
    assert_eq!(guide.lines.len(), 2);

    Ok(())
  }
}
