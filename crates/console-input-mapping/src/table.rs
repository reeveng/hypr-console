//! The table on this device, and where it is.
//!
//! Two programs write it -- the screen and the card it raises -- so where it
//! is and what is in it are here once rather than in both.
//!
//! Writing the file is the whole of a move now. It used to be half: a button's
//! meaning lived in an InputPlumber profile under `/etc`, so saying a job had
//! moved meant asking root to write the profiles again, and the screen carried
//! the one line in this repository that crossed into `/etc` on someone's say
//! so. The profile no longer decides what a button means -- it says only what
//! each button is -- and the daemon reads this file itself. There is nothing
//! left to make true.

use std::collections::btree_map::Entry;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, LocalFiles, Reader, Stored, Writer, filesystem};
use console_device_external_programs::{LocalPrograms, Programs};
use console_core_never::Never;
use console_device_locations::{LocalPlaces, Locations};
use console_core_schema::Codec;
use console_input_bindings::moved::{Shortcuts, Tasks, path_in};
use console_input_actions::actions::{MappedAction, Table, special_workspace_job};
use console_input_gamepad::front::{DEVICES, Front, Read, capabilities_command};

use crate::Unmapped;
use crate::update::ShortcutStorage;
use console_operating_system_atomic_writes::Unwritten;
use console_operating_system_unix::file_paths;
use console_program_contract::FilePath;

pub trait MappingServices {
  type Files: Reader + Writer + filesystem::FileSystem;
  type Places: Locations;
  type Commands: Programs;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn commands(&mut self) -> &mut Self::Commands;
}

pub struct LocalMappings {
  files: LocalFiles,
  places: LocalPlaces,
  commands: LocalPrograms,
}

impl LocalMappings {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        files: LocalFiles,
        places: LocalPlaces,
        commands: LocalPrograms,
      })
    }
  }
}

impl MappingServices for LocalMappings {
  type Files = LocalFiles;
  type Places = LocalPlaces;
  type Commands = LocalPrograms;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn commands(&mut self) -> &mut Self::Commands {
    &mut self.commands
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn at<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(home) = console_device_locations::home().run(places);
    let directory = match home {
      Some(directory) => directory,
      None => return Ok(None),
    };
    let Ok(path) = path_in(&directory);

    Ok(Some(path))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<Dependency: MappingServices>() -> impl Effect<Tasks, Never, Dependency> {
  |services: &mut Dependency| read_with(services)
}

fn read_with(services: &mut impl MappingServices) -> Result<Tasks, Never> {
  let Ok(home) = console_device_locations::home().run(services.places());

  match home {
    Some(directory) => {
      console_input_configuration::bindings::for_home(&directory).run(services.files())
    }
    None => Ok(Tasks::default()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn special_workspaces<Dependency: MappingServices>()
-> impl Effect<Vec<String>, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(mappings) = table().run(services);
    let Ok(every) = mappings.every();

    Ok(
      every
        .flat_map(|(job, _)| match &job.action {
          MappedAction::SpecialWorkspace(name) => Some(name.clone()),
          MappedAction::Builtin(_) => None,
        })
        .collect(),
    )
  }
}

fn read_at(path: &Path, files: &mut impl Reader) -> Result<Tasks, Unmapped> {
  let Ok(stored) = console_operating_system_atomic_writes::read(path).run(files);

  match stored {
    Stored::Text(contents) => {
      Tasks::read(&contents).map_err(|fault| Unmapped::Decoding(path.to_path_buf(), fault))
    }
    Stored::Absent => Ok(Tasks::default()),
    Stored::Failed(fault) => Err(Unmapped::Reading(path.to_path_buf(), fault)),
  }
}

pub enum Change<T> {
  Save(T),
  Retain(T),
}

#[must_use = "this effect does nothing until it is run"]
pub fn register_special_workspace<Dependency: MappingServices>(
  name: &str,
) -> impl Effect<(), Unmapped, Dependency> {
  move |services: &mut Dependency| {
    let Ok(job) = special_workspace_job(name);
    let slug = job.ok_or(Unmapped::InvalidWorkspaceName)?;

    change(move |jobs| {
      Ok(match jobs.moved.entry(slug) {
        Entry::Occupied(_) => Change::Retain(()),
        Entry::Vacant(entry) => {
          let _bindings = entry.insert(Vec::new());
          Change::Save(())
        }
      })
    })
    .run(services)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn change<Value, Dependency: MappingServices>(
  apply: impl FnOnce(&mut Tasks) -> Result<Change<Value>, Never>,
) -> impl Effect<Value, Unmapped, Dependency> {
  move |services: &mut Dependency| {
    let Ok(path) = at().run(services.places());
    let target = match path {
      Some(target) => target,
      None => return Err(Unmapped::NoOnes),
    };

    change_at(&target, apply, services.files())
  }
}

fn change_at<Value>(
  target: &Path,
  apply: impl FnOnce(&mut Tasks) -> Result<Change<Value>, Never>,
  files: &mut (impl Reader + Writer + filesystem::FileSystem),
) -> Result<Value, Unmapped> {
  let lock = lock_at(target, files);
  let _held = lock?;
  let current = read_at(target, files);
  let mut jobs = current?;
  let Ok(change) = apply(&mut jobs);

  match change {
    Change::Save(value) => {
      save_bindings(target, &jobs, files)?;
      Ok(value)
    }
    Change::Retain(value) => Ok(value),
  }
}

fn save_bindings(target: &Path, jobs: &Tasks, files: &mut impl Writer) -> Result<(), Unmapped> {
  let contents = Shortcuts
    .encode(jobs)
    .map_err(|fault| Unmapped::Encoding(target.to_path_buf(), fault))?;
  store(target, contents.as_bytes(), files)
}

impl ShortcutStorage for LocalFiles {
  fn initialize(&mut self, at: &FilePath, contents: &str) -> Result<(), Unmapped> {
    let Ok(path) = file_paths::decode(at);
    let create =
      console_operating_system_atomic_writes::whole_in_new_file_with_folders(path, contents.as_bytes());

    match create.run(self) {
      Ok(()) => Ok(()),
      Err(Unwritten::Moving(destination, fault)) => {
        match fault.kind().cmp(&std::io::ErrorKind::AlreadyExists) {
          std::cmp::Ordering::Equal => Ok(()),
          std::cmp::Ordering::Greater | std::cmp::Ordering::Less => {
            Err(Unmapped::Writing(Unwritten::Moving(destination, fault)))
          }
        }
      }
      Err(fault) => Err(Unmapped::Writing(fault)),
    }
  }

  fn restore(&mut self, at: &FilePath, contents: &str) -> Result<(), Unmapped> {
    let Ok(path) = file_paths::decode(at);
    let lock = lock_at(path, self);
    let _held = lock?;
    store(path, contents.as_bytes(), self)
  }
}

fn lock_at(
  path: &Path,
  files: &mut (impl Writer + filesystem::FileSystem),
) -> Result<std::fs::File, Unmapped> {
  match path.parent() {
    Some(holding) => filesystem::create_folders(holding)
      .run(files)
      .map_err(|fault| Unmapped::Holding(holding.to_path_buf(), fault))?,
    None => {}
  }

  let lock = path.with_extension("lock");
  let opened = console_operating_system_atomic_writes::open_lock_file(&lock)
    .run(files)
    .map_err(|fault| Unmapped::Locking(lock.clone(), fault));
  let file = opened?;
  let locked = filesystem::try_lock()
    .run(&mut &file)
    .map_err(|fault| Unmapped::Locking(lock, std::io::Error::from(fault)));
  locked?;
  Ok(file)
}

fn store(at: &Path, contents: &[u8], files: &mut impl Writer) -> Result<(), Unmapped> {
  console_operating_system_atomic_writes::whole(at, contents)
    .run(files)
    .map_err(Unmapped::Writing)
}

#[must_use = "this effect does nothing until it is run"]
pub fn table<Dependency: MappingServices>() -> impl Effect<Table, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(jobs) = read().run(services);

    Table::of(&jobs)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn front<Dependency: MappingServices>() -> impl Effect<Front, Never, Dependency> {
  |services: &mut Dependency| {
    let Ok(asking) = capabilities_command();
    let Ok(asked) = run_output(&asking).run(services.commands());
    let Ok(devices) = devices(services.files());

    Front::of(Read {
      said: &asked,
      devices: &devices,
    })
  }
}

fn devices(files: &mut impl filesystem::FileSystem) -> Result<String, Never> {
  Ok(match filesystem::read_text(DEVICES).run(files) {
    Ok(said) => said,

    Err(fault) => {
      console_core_logging::warn!("{DEVICES}: reading what this machine's inputs are: {fault}");
      String::new()
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn run_output<Dependency: Programs>(
  arguments: &[&str],
) -> impl Effect<String, Never, Dependency> {
  move |programs: &mut Dependency| output_with(arguments, programs)
}

fn output_with(arguments: &[&str], programs: &mut impl Programs) -> Result<String, Never> {
  match arguments.split_first() {
    Some((program, rest)) => captured_output(program, rest, arguments, programs),
    None => Ok(String::new()),
  }
}

fn captured_output(
  program: &str,
  rest: &[&str],
  arguments: &[&str],
  programs: &mut impl Programs,
) -> Result<String, Never> {
  let Ok(mut prepared_command) = console_device_external_programs::command_for(program);

  match programs.capture(prepared_command.args(rest)) {
    Ok(done) => utf8_output(arguments, &done.stdout),
    Err(fault) => {
      console_core_logging::warn!("{}: {fault}", arguments.join(" "));

      Ok(String::new())
    }
  }
}

fn utf8_output(arguments: &[&str], stdout: &[u8]) -> Result<String, Never> {
  Ok(match std::str::from_utf8(stdout) {
    Ok(text) => text.trim().to_string(),
    Err(fault) => {
      console_core_logging::warn!(
        "{}: command output is not UTF-8: {fault}",
        arguments.join(" ")
      );

      String::new()
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn opening_cannot_replace_a_file_and_reset_obeys_the_editor_lock()
  -> Result<(), Box<dyn std::error::Error>> {
    use crate::update::Defaults;

    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("mapping-defaults"),
    )?;
    let file = root.join("settings").join("buttons.toml");
    let Ok(at) = file_paths::encode(&file);
    let first = Defaults::Initialize(at.clone());
    let reset = Defaults::Restore(at);

    LocalFiles::run(first.save())?;
    let empty = read_at(&file, &mut LocalFiles)?;
    assert_eq!(empty, Tasks::default());

    let original = "[jobs]\nmenu = 'a'\n";
    store(&file, original.as_bytes(), &mut LocalFiles)?;
    LocalFiles::run(first.save())?;
    let guard = lock_at(&file, &mut LocalFiles)?;
    assert!(matches!(
      LocalFiles::run(reset.save()),
      Err(Unmapped::Locking(_, fault)) if fault.kind() == std::io::ErrorKind::WouldBlock
    ));
    let retained = LocalFiles::run(console_operating_system_atomic_writes::read_text(&file))?;
    assert_eq!(retained, original);

    drop(guard);
    LocalFiles::run(reset.save())?;
    let restored = read_at(&file, &mut LocalFiles)?;
    assert_eq!(restored, Tasks::default());
    LocalFiles::run(filesystem::remove_folder_tree(root))?;
    Ok(())
  }

  #[test]
  fn invalid_shortcuts_are_rejected_before_replacing_the_file()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("mapping-validate"),
    )?;
    let file = root.join("buttons.toml");
    let original = "[jobs]\nmenu = 'a'\n";
    store(&file, original.as_bytes(), &mut LocalFiles)?;
    let result = change_at(
      &file,
      |jobs| {
        let Ok(invalid) = console_input_bindings::Binding::pad("not-a-button");
        jobs.moved.insert("menu".to_owned(), vec![invalid]);
        Ok(Change::Save(()))
      },
      &mut LocalFiles,
    );
    assert!(matches!(result, Err(Unmapped::Encoding(_, _))));
    let held = LocalFiles::run(console_operating_system_atomic_writes::read_text(&file))?;
    assert_eq!(held, original);
    LocalFiles::run(filesystem::remove_folder_tree(root))?;
    Ok(())
  }

  #[test]
  fn overlapping_edits_do_not_overwrite_the_shortcut_table()
  -> Result<(), Box<dyn std::error::Error>> {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("mapping-lock"),
    );
    let root = fresh?;
    let file = root.join("buttons.toml");
    let locked = lock_at(&file, &mut LocalFiles);
    let guard = locked?;

    assert!(matches!(
      change_at(&file, |_| Ok(Change::Save(())), &mut LocalFiles),
      Err(Unmapped::Locking(_, fault)) if fault.kind() == std::io::ErrorKind::WouldBlock
    ));
    drop(guard);

    let saved = change_at(
      &file,
      |jobs| {
        jobs
          .moved
          .insert("special-workspace-notes".to_owned(), Vec::new());
        Ok(Change::Save(()))
      },
      &mut LocalFiles,
    );
    saved?;
    let read = read_at(&file, &mut LocalFiles);
    let jobs = read?;

    assert!(jobs.moved.contains_key("special-workspace-notes"));
    let removed = LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      root,
    ));
    removed?;
    Ok(())
  }
}
