//! Where a panel keeps what it remembers about itself between openings.
//!
//! Under the state directory rather than the cache, because these are things
//! the desktop remembers about itself rather than things it can work out
//! again. One file each, named for the panel and for the note, so a panel that
//! learns to remember something new does not have to be taught where.
//!
//! None of it is required to work. A file that cannot be read or written is a
//! panel that opens the way it did before there was one.

use console_core_atomic_writes::{Effect, LocalFiles, Reader, Writer, filesystem};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_places::{APPLICATION, Base, LocalPlaces, Locations};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note<'a> {
  pub program: &'a str,
  pub called: &'a str,
}

pub trait PanelStorage {
  type Places: Locations;
  type Files: filesystem::FileSystem + Reader + Writer;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn lock_for_save(&mut self, file: &File) -> io::Result<()>;
}

pub struct LocalNotes {
  places: LocalPlaces,
  files: LocalFiles,
}

impl LocalNotes {
  pub(crate) fn new() -> Result<Self, Never> {
    Ok(Self {
      places: LocalPlaces,
      files: LocalFiles,
    })
  }

  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      let Ok(storage) = Self::new();

      Ok(storage)
    }
  }
}

impl PanelStorage for LocalNotes {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn lock_for_save(&mut self, file: &File) -> io::Result<()> {
    console_core_atomic_writes::run_shared(console_core_atomic_writes::filesystem::lock(), file)?;
    Ok(())
  }
}

pub(crate) struct NoteFile<'a>(&'a OsStr);

impl<'a> NoteFile<'a> {
  pub(crate) fn new(name: &'a str) -> Result<Option<Self>, Never> {
    let path = Path::new(name);

    Ok(
      path
        .file_name()
        .reject(|component| *component != path.as_os_str())
        .map(Self),
    )
  }
}

impl AsRef<Path> for NoteFile<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn beside<Dependency: Locations>(
  note: Note<'_>,
) -> impl Effect<Option<PathBuf>, Never, Dependency> {
  move |places: &mut Dependency| {
    let state = Base::State.user().run(places)?;

    under(state.as_deref(), note)
  }
}

fn under(state: Option<&Path>, note: Note<'_>) -> Result<Option<PathBuf>, Never> {
  let Note { program, called } = note;

  let name = format!("{program}.{called}");
  let Ok(file) = NoteFile::new(&name);

  Ok(
    state
      .zip(file)
      .map(|(base, leaf)| base.join(APPLICATION).join("panel").join(leaf)),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn write<Dependency: PanelStorage>(
  note: Note<'_>,
  said: &str,
) -> impl Effect<(), Never, Dependency> {
  move |storage: &mut Dependency| write_with(note, said, storage)
}

#[must_use = "this effect does nothing until it is run"]
#[doc = "Keep the last editing position readable only by the owner."]
pub fn remember<Dependency: PanelStorage>(
  note: Note<'_>,
  value: &str,
) -> impl Effect<(), Never, Dependency> {
  use std::os::unix::fs::PermissionsExt;

  move |storage: &mut Dependency| {
    let Ok(previous) = read(note).run(storage);
    let saved = match previous.as_deref() {
      Some(text) => text,
      None => "",
    };

    match saved.cmp(value) {
      std::cmp::Ordering::Equal => return Ok(()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }

    let Ok(location) = beside(note).run(storage.places());
    let path = match location {
      Some(path) => path,
      None => return Ok(()),
    };
    let write = console_core_atomic_writes::whole_with_folders_and_permissions(
      &path,
      value.as_bytes(),
      std::fs::Permissions::from_mode(0o600),
    );

    match write.run(storage.files()) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console: saving window state: {fault}"),
    }

    Ok(())
  }
}

fn write_with(note: Note<'_>, said: &str, storage: &mut impl PanelStorage) -> Result<(), Never> {
  let Ok(beside) = beside(note).run(storage.places());

  let path = match beside {
    Some(path) => path,
    None => return Ok(()),
  };

  let holding = match path.parent() {
    Some(holding) => holding,
    None => return Ok(()),
  };

  match filesystem::create_folders(holding).run(storage.files()) {
    Ok(_) => {}
    Err(fault) => {
      console_core_logging::warn!(
        "console: {}: keeping a panel's note: {fault}",
        holding.display()
      );

      return Ok(());
    }
  }

  match console_core_atomic_writes::whole(&path, said.as_bytes()).run(storage.files()) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!(
      "console: {}: keeping a panel's note: {fault}",
      path.display()
    ),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: PanelStorage>(
  note: Note<'_>,
) -> impl Effect<Option<String>, Never, Dependency> {
  move |storage: &mut Dependency| {
    let Ok(beside) = beside(note).run(storage.places());

    let path = match beside {
      Some(path) => path,
      None => return Ok(None),
    };

    match filesystem::read_text(&path).run(storage.files()) {
      Ok(text) => Ok(Some(text)),
      Err(fault) => match ::core::cmp::Ord::cmp(
        &::core::convert::identity(fault.kind()),
        &::core::convert::identity(std::io::ErrorKind::NotFound),
      ) {
        ::core::cmp::Ordering::Equal => Ok(None),
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          console_core_logging::debug!("reading the panel note at {}: {fault}", path.display());
          Ok(None)
        }
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_note_is_named_for_the_panel_and_for_itself() {
    assert_eq!(
      under(
        Some(Path::new("/home/console-test/.local/state")),
        Note {
          program: "settings-panel",
          called: "tab"
        }
      ),
      Ok(Some(PathBuf::from(
        "/home/console-test/.local/state/console/panel/settings-panel.tab"
      )))
    );
  }

  #[test]
  fn a_note_name_cannot_leave_its_directory() {
    let base = Some(Path::new("/home/console-test/.local/state"));

    for program in ["/elsewhere", "../parent", "also/subdirectory"] {
      assert_eq!(
        under(
          base,
          Note {
            program,
            called: "tab"
          }
        ),
        Ok(None)
      );
    }
  }

  #[test]
  fn nothing_named_is_nothing_remembered() {
    assert_eq!(
      under(
        None,
        Note {
          program: "settings-panel",
          called: "tab"
        }
      ),
      Ok(None)
    );
  }
}
