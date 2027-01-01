//! Import the known one-value files with a single locked atomic replacement.
//! Leave older installations able to use their files. No directory, no
//! candidates or a repeat run requires no write.

use console_core_state_machine::{EffectDependencies, Never, Service};
use std::{io, path::Path};

use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, filesystem};
use console_core_schema::{Codec, Schema, traversal};

use super::{ConfigurationSchema, Field, InvalidField, Value};
use crate::{LocalDefaults, NAMED, Profile, profile};

#[derive(Clone, Copy)]
struct ReadLegacy(Field);

impl EffectDependencies for ReadLegacy {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::Console])
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Migration {
  Unchanged,
  Imported(Vec<Field>),
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  match result {
    Ok(value) => Ok(Some(value)),
    Err(fault) => (fault.kind() == io::ErrorKind::NotFound)
      .then_some(None)
      .ok_or(fault),
  }
}

impl Field {
  pub(super) fn legacy(
    self,
    folder: &Path,
    files: &mut impl Reader,
  ) -> io::Result<Option<Value>> {
    let Ok(definition) = self.describe();
    let path = folder.join(definition.key);
    let read = console_operating_system_atomic_writes::read_bounded_text(&path, 128).run(files);
    let candidate = optional(read)?;
    let text = match candidate {
      Some(text) => text,
      None => return Ok(None),
    };

    match self.decode(&text) {
      Ok(value) => Ok(Some(value)),
      Err(InvalidField(_)) => {
        console_core_logging::warn!("console-device-preferences: ignoring invalid {}", path.display());
        Ok(None)
      }
    }
  }
}

impl ConfigurationSchema {
  #[must_use = "run at session startup to import previously saved choices"]
  pub fn migrate(&self, folder: &Path) -> impl Effect<Migration, io::Error, LocalDefaults> {
    move |_: &mut LocalDefaults| {
      let available = optional(LocalFiles::run(filesystem::open_read_only(folder)))?;
      let directory = match available {
        Some(directory) => directory,
        None => return Ok(Migration::Unchanged),
      };
      console_operating_system_atomic_writes::run_shared(filesystem::try_lock(), &directory)?;
      self.import_locked(folder)
    }
  }

  fn import_locked(&self, folder: &Path) -> io::Result<Migration> {
    let at = folder.join(NAMED);
    let mut text = profile::text(&at, &mut LocalFiles).map_err(io::Error::other)?;
    let Ok(existing) = Profile::from_text(&text);
    let candidates = self.missing(&existing, folder, &mut LocalFiles)?;

    match candidates.as_slice() {
      [] => return Ok(Migration::Unchanged),
      [_, ..] => {}
    }

    let Ok(imported) = append(&mut text, candidates);
    crate::commit(&at, &text)?;
    Ok(Migration::Imported(imported))
  }

  fn missing<Files: Reader>(
    &self,
    existing: &Profile,
    folder: &Path,
    files: &mut Files,
  ) -> io::Result<Vec<Value>> {
    let missing: Vec<_> = self
      .fields
      .iter()
      .flat_map(|field| {
        let Ok(definition) = field.describe();
        let Ok(saved) = existing.value(definition.key);
        saved.is_none().then_some(ReadLegacy(*field))
      })
      .collect();
    let reads = traversal::collect(&missing, |ReadLegacy(field)| {
      move |reader: &mut Files| field.legacy(folder, reader)
    });

    match reads.run(files) {
      Ok(candidates) => Ok(candidates.into_iter().flatten().collect()),
      Err(traversal::Failure::Operation(error)) => Err(error),
      Err(traversal::Failure::TooManyRequests | traversal::Failure::Interrupted) => {
        Err(io::Error::other("incomplete legacy defaults scan"))
      }
    }
  }
}

fn append(
  text: &mut String,
  candidates: Vec<Value>,
) -> Result<Vec<Field>, console_core_never::Never> {
  let mut imported = Vec::new();

  match text.chars().next_back() {
    None | Some('\n') => {}
    Some(_) => text.push('\n'),
  }

  for value in candidates {
    let Ok(field) = value.field();
    let Ok(definition) = field.describe();
    let Ok(encoded) = value.encode();

    text.push_str(&format!("{}={encoded}\n", definition.key));
    imported.push(field);
  }

  Ok(imported)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::FACTORY;
  use crate::input::{ACCELERATION, CAPS_LOCK, DESKTOP, SPEED, ViewerDelay, WINDOW_PLACEMENT};
  use console_operating_system_atomic_writes::{read_text, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, fresh};

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn imports_only_valid_missing_assignments_and_never_promotes_factory_values()
  -> Result<(), Failure> {
    let folder = LocalTemporaryDirectories::run(fresh("desktop-migration"))?;
    setup(&folder)?;
    let result = LocalDefaults::run(DESKTOP.migrate(&folder))?;
    assert_eq!(
      result,
      Migration::Imported(vec![Field::CapsLock, Field::Speed, Field::Acceleration])
    );
    verify(&folder)?;
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }

  fn setup(folder: &Path) -> Result<(), Failure> {
    LocalFiles::run(whole(
      &folder.join(NAMED),
      b"# personal\r\nclock=12\r\nnew-window-workspace=current",
    ))?;
    LocalFiles::run(whole(
      &folder.join(FACTORY),
      b"consoleos-input-delay-ms=4\nsearch=local\n",
    ))?;
    LocalFiles::run(whole(&folder.join(WINDOW_PLACEMENT), b"new"))?;
    LocalFiles::run(whole(&folder.join(ViewerDelay::FILE), b"9"))?;
    setup_input(folder)
  }

  fn setup_input(folder: &Path) -> Result<(), Failure> {
    LocalFiles::run(whole(&folder.join(SPEED), b"+80\n"))?;
    LocalFiles::run(whole(&folder.join(ACCELERATION), b""))?;
    LocalFiles::run(whole(&folder.join(CAPS_LOCK), b"super\n"))?;
    Ok(())
  }

  fn verify(folder: &Path) -> Result<(), Failure> {
    let written = LocalFiles::run(read_text(&folder.join(NAMED)))?;
    assert_eq!(
      written,
      "# personal\r\nclock=12\r\nnew-window-workspace=current\ncaps-lock=super\npointer-speed=80\npointer-acceleration=\n"
    );
    let old = LocalFiles::run(read_text(&folder.join(SPEED)))?;
    assert_eq!(old, "+80\n");
    let again = LocalDefaults::run(DESKTOP.migrate(folder))?;
    assert_eq!(again, Migration::Unchanged);
    let Ok(profile) = LocalFiles::run(DESKTOP.load(folder));
    assert_eq!(profile.viewer_delay(), Ok(ViewerDelay::Four));
    Ok(())
  }

  #[test]
  fn an_empty_installation_needs_no_write() -> Result<(), Failure> {
    let folder = LocalTemporaryDirectories::run(fresh("empty-installation"))?;
    let result = LocalDefaults::run(DESKTOP.migrate(&folder))?;
    assert_eq!(result, Migration::Unchanged);
    let Ok(defaults) = LocalFiles::run(console_operating_system_atomic_writes::read(&folder.join(NAMED)));
    assert_eq!(defaults, console_operating_system_atomic_writes::Stored::Absent);
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    let missing = LocalDefaults::run(DESKTOP.migrate(&folder))?;
    assert_eq!(missing, Migration::Unchanged);
    Ok(())
  }

  #[test]
  fn busy_or_unreadable_input_leaves_the_original_intact_and_retries() -> Result<(), Failure> {
    let folder = LocalTemporaryDirectories::run(fresh("retry-migration"))?;
    setup_input(&folder)?;
    refuse(&folder)?;
    let result = LocalDefaults::run(DESKTOP.migrate(&folder))?;
    assert!(matches!(result, Migration::Imported(_)));
    LocalFiles::run(filesystem::remove_folder_tree(&folder))?;
    Ok(())
  }

  fn refuse(folder: &Path) -> Result<(), Failure> {
    let directory = LocalFiles::run(filesystem::open_read_only(folder))?;
    console_operating_system_atomic_writes::run_shared(filesystem::try_lock(), &directory)?;
    let busy = LocalDefaults::run(DESKTOP.migrate(folder)).map_err(|fault| fault.kind());
    assert_eq!(busy, Err(io::ErrorKind::WouldBlock));
    drop(directory);
    let at = folder.join(NAMED);
    LocalFiles::run(whole(&at, b"clock=12\n"))?;
    refuse_large_file(folder)?;
    let still = LocalFiles::run(read_text(&at))?;
    assert_eq!(still, "clock=12\n");
    Ok(())
  }

  fn refuse_large_file(folder: &Path) -> Result<(), Failure> {
    let old = folder.join(ViewerDelay::FILE);
    LocalFiles::run(whole(&old, &[b'0'; 129]))?;
    let oversized = LocalDefaults::run(DESKTOP.migrate(folder)).map_err(|fault| fault.kind());
    assert_eq!(oversized, Err(io::ErrorKind::FileTooLarge));
    LocalFiles::run(filesystem::remove_file(&old))?;
    Ok(())
  }
}
