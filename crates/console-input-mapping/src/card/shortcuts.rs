//! A focused application can publish a session-local list of key and label
//! pairs. These are plain text reference rows. Nothing here creates a binding.

use std::path::Path;

use console_input_button_guide::guide::{Line, Section};
use console_compositor::{ActiveWindow, LocalCompositor, ask};
use console_operating_system_atomic_writes::{LocalFiles, read_bounded_text};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, application_runtime};
use console_input_configuration::application::{self, MAX_BYTES, MAX_ROWS};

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
  file: application::ManifestName,
}

impl AsRef<Path> for Manifest<'_> {
  fn as_ref(&self) -> &Path {
    self.file.as_ref()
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

    match LocalFiles::run(read_bounded_text(&at, MAX_BYTES)) {
      Ok(text) => self.section(&text),
      Err(_unavailable) => Ok(None),
    }
  }

  fn section(&self, text: &str) -> Result<Option<Section>, Never> {
    let mut lines = Vec::new();

    let Ok(limit) = console_core_number_conversion::index(MAX_ROWS);

    for row in text.lines().take(limit) {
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
  let Ok(parsed) = application::row(row);
  Ok(parsed.map(|(button, does)| Line {
    button: button.to_string(),
    does: does.to_string(),
  }))
}

fn manifest(name: &str) -> Result<Option<Manifest<'_>>, Never> {
  let Ok(selected) = application::file_name(name);
  Ok(selected.map(|file| Manifest { name, file }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_focused_guide_receives_the_effective_application_shortcut() -> Result<(), &'static str> {
    use console_operating_system_atomic_writes::Effect;
    use console_input_configuration::bindings::{Input, Job, Tasks};
    let tasks = Tasks::read("[jobs]\n\"app.reader.find\" = \"keyboard: ctrl + k\"")
      .map_err(|_| "invalid settings")?;
    let Ok(mut app) = application::Registry::new("reader", tasks);
    let find = Job {
      slug: "find",
      defaults: &[(Input::Keyboard, &["ctrl"], "f")],
    };
    let Ok(_) = application::register([(find, "Find text", ())]).run(&mut app);
    let Ok(text) = app.manifest();
    let Ok(selected) = manifest("reader");
    let file = selected.ok_or("missing manifest")?;
    let Ok(section) = file.section(&text);
    let guide = section.ok_or("missing shortcuts")?;
    assert_eq!(guide.title, "Shortcuts for reader");
    assert_eq!(
      guide.lines,
      [Line {
        button: "ctrl + k".to_owned(),
        does: "Find text".to_owned()
      }]
    );
    Ok(())
  }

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
