//! File moves for the original Legion-to-Console migration.
//! Across mounts, GNU mv preserves metadata and uses the same exact
//! destination and no-overwrite behavior as the in-filesystem rename.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use console_operating_system_atomic_writes::filesystem::{self, FileSystem, ReadDir};
use console_operating_system_atomic_writes::{Effect, Writer, rename_without_overwriting};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_locations::Locations;
use console_operating_system_relative_paths::RelativePath;

use crate::machine::Commands;

pub struct HomeMove<'a> {
  pub old: &'a str,
  pub new: &'a str,
}

pub struct MovePaths<'a> {
  pub from: &'a Path,
  pub to: &'a Path,
}

pub enum Move {
  Finished,
  Skipped,
}

#[must_use = "this effect does nothing until it is run"]
pub fn move_home<'a, Places: Locations, Files: FileSystem + Writer, Processes: Commands>(
  paths: HomeMove<'a>,
) -> impl Effect<Move, io::Error, (Places, Files, Processes)> + 'a {
  move |(places, files, commands): &mut (Places, Files, Processes)| {
    move_home_with(paths, places, files, commands)
  }
}

fn move_home_with(
  HomeMove { old, new }: HomeMove<'_>,
  places: &mut impl Locations,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<Move> {
  let old_path = checked_relative(Path::new(old))?;
  let new_path = checked_relative(Path::new(new))?;
  let Ok(home) = console_device_locations::home().run(places);
  let home_2 = home.ok_or_else(|| io::Error::other("HOME is missing"))?;
  let before = home_2.join(old_path);
  let after = home_2.join(new_path);

  match filesystem::link_metadata(&before).run(files) {
    Ok(_) => {}
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(Move::Skipped),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  }

  let parent = after
    .parent()
    .ok_or_else(|| io::Error::other("destination has no parent"))?;
  filesystem::create_folders(parent).run(files)?;
  moved(
    MovePaths {
      from: &before,
      to: &after,
    },
    files,
    commands,
  )
}

fn checked_relative(path: &Path) -> io::Result<RelativePath<'_>> {
  RelativePath::new(path).map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))
}

#[must_use = "this effect does nothing until it is run"]
pub fn move_pictures<'a, Files: FileSystem + Writer, Processes: Commands>(
  paths: MovePaths<'a>,
) -> impl Effect<(), io::Error, (Files, Processes)> + 'a {
  move |(files, commands): &mut (Files, Processes)| move_pictures_with(paths, files, commands)
}

fn move_pictures_with(
  MovePaths { from, to }: MovePaths<'_>,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  let entries = match filesystem::read_directory(from).run(files) {
    Ok(entries) => entries,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(()),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };
  filesystem::create_folders(to).run(files)?;

  for entry in entries {
    let entry_2 = entry?;
    let name = entry_2.file_name();

    match name.as_encoded_bytes().first() {
      Some(b'.') => {}
      Some(_) | None => {
        let relative = checked_relative(Path::new(&name))?;
        let _outcome = moved(
          MovePaths {
            from: &entry_2.path(),
            to: &to.join(relative),
          },
          files,
          commands,
        )?;
      }
    }
  }

  match filesystem::remove_directory(from).run(files) {
    Ok(()) => Ok(()),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::DirectoryNotEmpty) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn sweep<'a, Files: FileSystem + Writer, Processes: Commands>(
  destination: &'a Path,
  patterns: &'a [String],
) -> impl Effect<(), io::Error, (Files, Processes)> + 'a {
  move |(files, commands): &mut (Files, Processes)| {
    sweep_into(destination, patterns, files, commands)
  }
}

fn sweep_into(
  destination: &Path,
  patterns: &[String],
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  filesystem::create_folders(destination).run(files)?;

  sweep_patterns(destination, patterns, files, commands)
}

fn sweep_patterns(
  destination: &Path,
  patterns: &[String],
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  for pattern in patterns {
    sweep_pattern(destination, Path::new(pattern), files, commands)?;
  }

  Ok(())
}

fn sweep_pattern(
  destination: &Path,
  source: &Path,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  let parent = source
    .parent()
    .ok_or_else(|| io::Error::other("pattern has no parent"))?;
  let name = source
    .file_name()
    .and_then(|name| name.to_str())
    .ok_or_else(|| io::Error::other("pattern has no name"))?;

  match name.split_once('*') {
    Some((prefix, suffix)) => sweep_directory(
      parent,
      destination,
      NamePattern { prefix, suffix },
      files,
      commands,
    ),
    None => {
      let relative = checked_relative(Path::new(name))?;
      moved(
        MovePaths {
          from: source,
          to: &destination.join(relative),
        },
        files,
        commands,
      )
      .map(|_outcome| ())
    }
  }
}

fn sweep_directory(
  parent: &Path,
  destination: &Path,
  pattern: NamePattern<'_>,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  let entries = match filesystem::read_directory(parent).run(files) {
    Ok(entries) => entries,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(()),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };

  sweep_matches(entries, destination, pattern, files, commands)
}

struct NamePattern<'a> {
  prefix: &'a str,
  suffix: &'a str,
}

fn sweep_matches(
  entries: ReadDir,
  destination: &Path,
  pattern: NamePattern<'_>,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<()> {
  for entry in entries {
    let item = entry?;
    let file = item.file_name();

    let rest = match file
      .as_encoded_bytes()
      .strip_prefix(pattern.prefix.as_bytes())
    {
      Some(rest) => rest,
      None => continue,
    };

    match rest
      .ends_with(pattern.suffix.as_bytes())
      .then_some(file.as_os_str())
    {
      Some(matched) => {
        let name = checked_relative(Path::new(matched))?;
        let _outcome = moved(
          MovePaths {
            from: &item.path(),
            to: &destination.join(name),
          },
          files,
          commands,
        )?;
      }
      None => {}
    }
  }

  Ok(())
}

fn moved(
  MovePaths { from, to }: MovePaths<'_>,
  files: &mut (impl FileSystem + Writer),
  commands: &mut impl Commands,
) -> io::Result<Move> {
  match rename_without_overwriting(from, to).run(files) {
    Ok(()) => Ok(Move::Finished),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::CrossesDevices) {
      Ordering::Equal => move_across_mounts(MovePaths { from, to }, files, commands),
      Ordering::Less | Ordering::Greater => match (
        fault.kind().cmp(&io::ErrorKind::NotFound),
        fault.kind().cmp(&io::ErrorKind::AlreadyExists),
      ) {
        (Ordering::Equal, _) | (_, Ordering::Equal) => Ok(Move::Skipped),
        (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => Err(fault),
      },
    },
  }
}

fn move_across_mounts(
  MovePaths { from, to }: MovePaths<'_>,
  files: &mut impl FileSystem,
  commands: &mut impl Commands,
) -> io::Result<Move> {
  let Ok(mut command) = Program::Mv.command();
  let status = commands.status(
    command
      .args(["--no-clobber", "--no-target-directory", "--"])
      .arg(from)
      .arg(to),
  )?;

  match status.code() {
    Some(0) => checked_source(from, files),
    Some(_) | None => Err(io::Error::other(format!(
      "moving {} to {}: {status}",
      from.display(),
      to.display()
    ))),
  }
}

fn checked_source(from: &Path, files: &mut impl FileSystem) -> io::Result<Move> {
  Ok(match filesystem::link_metadata(from).run(files) {
    Ok(_present) => Move::Skipped,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => Move::Finished,
      Ordering::Less | Ordering::Greater => {
        console_core_logging::warn!("cannot check migration source {}: {fault}", from.display());
        Move::Skipped
      }
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::machine::LocalCommands;
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_atomic_writes::whole;

  #[test]
  fn sweep_matches_literally_and_leaves_existing_destinations_alone()
  -> Result<(), Box<dyn std::error::Error>> {
    let root = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private("migration-sweep"),
    )?;
    let source = root.join("source");
    let attic = root.join("attic");
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&source),
    )?;
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_directory(&attic),
    )?;
    LocalFiles::run(whole(&source.join("legion-original.desktop"), b"original"))?;
    check_sweep(&source, &attic)?;

    check_attic(root, &source, &attic)
  }

  #[cfg(test)]
  fn check_sweep(
    source: &std::path::PathBuf,
    attic: &std::path::PathBuf,
  ) -> Result<(), Box<dyn std::error::Error>> {
    LocalFiles::run(whole(&source.join("legion-Bob's notes.desktop"), b"move"))?;
    LocalFiles::run(whole(&source.join("legion-unrelated.txt"), b"leave"))?;
    LocalFiles::run(whole(
      &attic.join("legion-original.desktop"),
      b"prior backup",
    ))?;

    sweep(
      attic,
      &[source.join("legion-*.desktop").display().to_string()],
    )
    .run(&mut (LocalFiles, LocalCommands))?;
    Ok(())
  }

  #[cfg(test)]
  fn check_attic(
    root: std::path::PathBuf,
    source: &std::path::PathBuf,
    attic: &std::path::PathBuf,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let backup = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(attic.join("legion-original.desktop")),
    )?;
    let original = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(source.join("legion-original.desktop")),
    )?;
    let moved = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(attic.join("legion-Bob's notes.desktop")),
    )?;
    let unrelated = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(source.join("legion-unrelated.txt")),
    )?;
    assert_eq!(backup, b"prior backup");
    assert_eq!(original, b"original");
    assert_eq!(moved, b"move");
    assert_eq!(unrelated, b"leave");
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      root,
    ))?;
    Ok(())
  }
}
