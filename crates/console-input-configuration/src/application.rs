//! App-local overrides and the focused app's read-only shortcut list.
//! Registration never installs a global accelerator.

use console_operating_system_atomic_writes::{Effect, Reader, Writer, filesystem};
use console_core_never::Never;
use console_device_locations::Locations;
use std::path::Path;

use crate::bindings::{self, Binding, Job, KeyConfiguration, Registration, Shortcuts, Tasks};

pub use console_input_bindings::manifest::{MAX_BYTES, MAX_ROWS, ManifestName, file_name, row};

#[derive(Default)]
pub struct Registry {
  name: String,
  tasks: Tasks,
  lines: Vec<String>,
}

impl Registry {
  pub fn new(name: &str, tasks: Tasks) -> Result<Self, Never> {
    Ok(Self {
      name: name.to_owned(),
      tasks,
      lines: Vec::new(),
    })
  }

  #[must_use]
  pub fn open<Places: Locations, Files: Reader>(
    name: &str,
  ) -> impl Effect<Self, Never, (Places, Files)> {
    move |(places, files): &mut (Places, Files)| {
      let Ok(home) = console_device_locations::home().run(places);
      let tasks = match home {
        Some(directory) => {
          let Ok(saved) = bindings::for_home(&directory).run(files);
          saved
        }
        None => Tasks::default(),
      };
      Self::new(name, tasks)
    }
  }

  fn specific(&self, slug: &str) -> Result<Option<&[Binding]>, Never> {
    self.tasks.bound(&format!("app.{}.{slug}", self.name))
  }

  fn priority(&self, slug: &str) -> Result<Priority, Never> {
    let Ok(specific) = self.specific(slug);
    let Ok(shared) = self.tasks.bound(slug);

    Ok(match (specific, shared) {
      (Some(_), _) => Priority::Application,
      (None, Some(_)) => Priority::Shared,
      (None, None) => Priority::Default,
    })
  }

  pub fn overrides(&self, slug: &str) -> Result<Option<&[Binding]>, Never> {
    let Ok(specific) = self.specific(slug);

    match specific {
      Some(found) => Ok(Some(found)),
      None => self.tasks.bound(slug),
    }
  }

  fn record(&mut self, chord: Binding, label: &str) -> Result<(), Never> {
    let Ok(entry) = console_input_bindings::manifest::line(chord, label);

    match (entry, u32::try_from(self.lines.len())) {
      (Some(line), Ok(0..MAX_ROWS)) => self.lines.push(line),
      _ => {}
    }

    Ok(())
  }

  pub fn manifest(&self) -> Result<String, Never> {
    let mut text = String::new();

    for line in &self.lines {
      match text.len().checked_add(line.len()).map(u32::try_from) {
        Some(Ok(0..MAX_BYTES)) => {
          text.push_str(line);
          text.push('\n');
        }
        Some(Ok(MAX_BYTES..)) | None => break,
        Some(Err(_too_wide)) => break,
      }
    }

    Ok(text)
  }

  #[must_use]
  pub fn publish<Places: Locations, Files: filesystem::FileSystem + Writer>(
    &self,
  ) -> impl Effect<(), Never, (Places, Files)> {
    move |(places, files): &mut (Places, Files)| {
      let Ok(runtime) = console_device_locations::application_runtime().run(places);
      let Ok(file) = file_name(&self.name);
      let (directory, leaf) = match (runtime, file) {
        (Some(root), Some(leaf)) => (root.join("shortcuts"), leaf),
        _ => return Ok(()),
      };

      self.write_manifest(&directory, leaf, files)
    }
  }

  fn write_manifest(
    &self,
    directory: &Path,
    leaf: ManifestName,
    files: &mut (impl filesystem::FileSystem + Writer),
  ) -> Result<(), Never> {
    match filesystem::create_folders(directory).run(files) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("creating shortcut directory: {fault}");
        return Ok(());
      }
    }

    let Ok(text) = self.manifest();

    match console_operating_system_atomic_writes::publish(&directory.join(leaf), text.as_bytes()).run(files) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("publishing application shortcuts: {fault}"),
    }

    Ok(())
  }
}

impl KeyConfiguration for Registry {
  fn bindings(&self, job: Job) -> Result<Vec<Binding>, Never> {
    let Ok(overrides) = self.overrides(job.slug);

    match overrides {
      Some(custom) => Ok(custom.to_vec()),
      None => bindings::defaults(job.defaults),
    }
  }
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
enum Priority {
  Application,
  Shared,
  Default,
}

#[doc = "Register app-specific choices before shared overrides and remaining defaults."]
#[must_use]
pub fn register<Action: Copy, const N: usize>(
  definitions: [(Job, &'static str, Action); N],
) -> impl Effect<Shortcuts<Action>, Never, Registry> {
  move |registry: &mut Registry| {
    let mut shortcuts = Shortcuts::default();
    let mut ordered = definitions;
    ordered.sort_by_cached_key(|(job, _, _)| {
      let Ok(priority) = registry.priority(job.slug);
      priority
    });

    for (job, label, action) in ordered {
      let Ok(chords) = registry.bindings(job);

      for chord in chords {
        let Ok(found) = shortcuts.insert(&chord, action);

        match found {
          Registration::Added => {
            let Ok(()) = registry.record(chord, label);
          }
          Registration::AlreadyBound | Registration::Unsupported => {}
        }
      }
    }

    Ok(shortcuts)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::bindings::{Chord, Focus, Input};
  use console_input_event_devices::KeyCode;

  const FIND: Job = Job {
    slug: "find",
    defaults: &[(Input::Keyboard, &["ctrl"], "f")],
  };
  const OPEN: Job = Job {
    slug: "open",
    defaults: &[(Input::Keyboard, &["ctrl"], "o")],
  };

  #[test]
  fn application_overrides_win_without_changing_other_apps_or_global_jobs()
  -> Result<(), console_input_bindings::Unbound> {
    let settings = Tasks::read(
      r#"[jobs]
      find = "keyboard: ctrl + k"
      "app.reader.find" = "keyboard: ctrl + o"
      "app.writer.find" = ""
    "#,
    )?;
    let serialized = settings.serialize()?;
    let saved = Tasks::read(&serialized)?;
    let jobs = [(OPEN, "Open", "open"), (FIND, "Find", "find")];
    let code = u32::from(KeyCode::KEY_O.0);

    for (id, action, guide) in [
      ("reader", "find", "ctrl + o\tFind\n"),
      ("writer", "open", "ctrl + o\tOpen\n"),
      ("other", "open", "ctrl + k\tFind\nctrl + o\tOpen\n"),
    ] {
      let Ok(mut app) = Registry::new(id, saved.clone());
      let Ok(keys) = register(jobs).run(&mut app);
      let chord = Chord { code, depressed: 4 };
      assert_eq!(keys.action(chord, Focus::Text), Ok(Some(action)));
      assert_eq!(app.manifest(), Ok(guide.to_owned()));
    }

    Ok(())
  }

  #[test]
  fn the_manifest_counts_the_final_newline_and_never_publishes_partial_rows() {
    let label = "a".repeat(125);
    let Ok(chord) = Binding::chord(Input::Keyboard, &[], "k");
    let mut registry = Registry::default();

    for _ in 1..MAX_ROWS {
      let Ok(()) = registry.record(chord.clone(), &label);
    }

    let Ok(prefix) = registry.manifest();
    let Ok(()) = registry.record(chord.clone(), &format!("{label}b"));

    assert_eq!(registry.manifest(), Ok(prefix));

    assert_eq!(registry.lines.pop(), Some(format!("k\t{label}b")));

    let Ok(()) = registry.record(chord.clone(), &label);
    let Ok(()) = registry.record(chord, "extra");
    let Ok(manifest) = registry.manifest();

    assert_eq!(u32::try_from(manifest.len()), Ok(MAX_BYTES));
    assert_eq!(u32::try_from(registry.lines.len()), Ok(MAX_ROWS));
    assert!(manifest.ends_with('\n'));
  }

  #[test]
  fn a_second_registration_appends_without_injecting_manifest_rows() {
    let mut registry = Registry::default();
    let Ok(_) = register([(FIND, "Find", ())]).run(&mut registry);
    let Ok(_) = register([(OPEN, "Open\nBad\tTitle", ())]).run(&mut registry);
    let Ok(_) = register([(OPEN, "Open", ())]).run(&mut registry);
    assert_eq!(
      registry.manifest(),
      Ok("ctrl + f\tFind\nctrl + o\tOpen\n".to_owned())
    );
  }
}
