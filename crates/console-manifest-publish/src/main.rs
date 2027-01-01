//! Build the public copy of this, with no one's name in it.
//!
//!     console-manifest-publish ~/Documents/projects/hypr-console
//!
//! The path is written over rather than made from nothing: everything there
//! goes except `.git`, which is the history the copy is committed into, and
//! `target`, which is cargo's. That is what lets the suite run where the copy
//! lands. Two of the tests read the history of `desktop.conf` -- the gate that
//! catches a name leaving the manifest with nothing sweeping it -- and in a
//! directory that is not a checkout they can only say that they could not look.
//!
//! What is kept is also what the name check does not read. It used to skip
//! `.git` alone, which is the same list written twice and one of them short:
//! cargo writes an absolute path into every `.d` file it makes, so a person
//! who ran the suite in the copy by hand could never publish into it again --
//! forty files no one carries and no one pushes, each of them saying whose
//! machine built them. The build this does redirects `CARGO_TARGET_DIR` into
//! the private tree and leaves no `target` there at all, which is why that
//! went unseen for as long as it did.

use console_operating_system_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_core_arguments::{Command, Flag, Operands, Presence, Takes, ValidationError};
use console_operating_system_directory_listing::{Descend, Unlisted};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_manifest_publish::names::{self, Watched};
use console_manifest_publish::papers;
use console_manifest_publish::tree;
use console_repository::tracked::{Untracked, tracked};
use console_operating_system_relative_paths::{InvalidRelativePath, RelativePath};

mod privacy;

fn main() -> ExitCode {
  let said: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = console_core_arguments::run_main(&COMMAND, &said, copy, run);

  code
}

console_core_failures::failure! {
  #[derive(Debug)]
  enum Unpublished {
    Rootless(fault: console_repository::NotFound) => "{fault}",
    Read(at: PathBuf, fault: std::io::Error) =>
      ("{} could not be read: {fault}", at.display()),
    Uncleared(at: PathBuf, fault: std::io::Error) =>
      ("{} could not be cleared: {fault}", at.display()),
    Holding(at: PathBuf, fault: std::io::Error) =>
      ("{} could not be made: {fault}", at.display()),
    Unwritten(why: console_operating_system_atomic_writes::Unwritten) => "{why}",
    NotAName(at: PathBuf) => ("{} is not a name git can be given", at.display()),
    InvalidPath(why: InvalidRelativePath) => "{why}",
    Untracked(why: Untracked) => "{why}",
    PrivacyCheckIncomplete => "The export privacy check did not finish.",
  }
}

impl std::error::Error for Unpublished {}

impl From<console_repository::NotFound> for Unpublished {
  fn from(fault: console_repository::NotFound) -> Self {
    Unpublished::Rootless(fault)
  }
}

const COPY: [&str; 1] = ["COPY"];

const EXPORT_ONLY: Flag = Flag {
  spelling: "--export-only",
  takes: Takes::None,
  about: "check the public copy for personal identifiers and leave the build to CI",
};

const PRIVATE_IDENTIFIERS: Flag = Flag {
  spelling: "--private-identifiers",
  takes: Takes::Value("FILE"),
  about: "also check for identifiers from FILE, one per line",
};

const COMMAND: Command = Command {
  name: "console-manifest-publish",
  about: "build the public copy of this tree at COPY, with no one's name in it",
  flags: &[EXPORT_ONLY, PRIVATE_IDENTIFIERS],
  operands: Operands::Named(&COPY),
};

struct Publication {
  where_: PathBuf,
  export_only: Presence,
  private_identifiers: Option<PathBuf>,
}

fn copy(said: &[String]) -> Result<Publication, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, said)?;
  let [at] = line.exactly(COPY)?;
  let Ok(export_only) = line.presence(EXPORT_ONLY);
  let Ok(private_identifiers) = line.value(PRIVATE_IDENTIFIERS);

  Ok(Publication {
    where_: PathBuf::from(at),
    export_only,
    private_identifiers: private_identifiers.map(PathBuf::from),
  })
}

fn run(publication: Publication) -> Result<ExitCode, Unpublished> {
  let Publication {
    where_,
    export_only,
    private_identifiers,
  } = publication;
  let repository = console_repository::LocalFiles::run(console_repository::root())?;
  let identifiers = match private_identifiers {
    Some(file) => {
      let source = read(&file)?;

      source
        .lines()
        .map(str::trim)
        .reject(|line| line.is_empty())
        .map(|line| Watched {
          name: line.to_owned(),
          what: "an identifier from the private file",
        })
        .collect()
    }
    None => Vec::new(),
  };

  publish(&repository, &where_)?;
  println!("built {}", where_.display());
  check(&repository, &where_, export_only, identifiers)
}

const KEPT: [&str; 2] = [".git", "target"];

enum EntryDisposition {
  Retained,
  Exported,
}

impl From<bool> for EntryDisposition {
  fn from(kept: bool) -> Self {
    match kept {
      true => Self::Retained,
      false => Self::Exported,
    }
  }
}

fn listed(
  where_: &Path,
) -> Result<Option<console_operating_system_atomic_writes::filesystem::ReadDir>, Unpublished> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(where_),
  ) {
    Ok(held) => Ok(Some(held)),
    Err(_nothing_there) => Ok(None),
  }
}

fn delete_path(
  entry: console_operating_system_atomic_writes::filesystem::DirectoryEntry,
) -> Result<(), Unpublished> {
  let path = entry.path();
  let what = entry
    .file_type()
    .map_err(|fault| Unpublished::Read(path.clone(), fault))?;

  match DirectoryKind::from(what.is_dir()) {
    DirectoryKind::Directory => LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&path),
    ),
    DirectoryKind::Other => console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_file(&path),
    ),
  }
  .map_err(|fault| Unpublished::Uncleared(path, fault))
}

fn remove_entry(
  where_: &Path,
  entry: std::io::Result<console_operating_system_atomic_writes::filesystem::DirectoryEntry>,
) -> Result<(), Unpublished> {
  let entry_2 = entry.map_err(|fault| Unpublished::Read(where_.to_path_buf(), fault))?;
  let name = entry_2.file_name();
  let kept = KEPT.iter().any(|keep| std::ffi::OsStr::new(keep) == name);

  match EntryDisposition::from(kept) {
    EntryDisposition::Retained => Ok(()),
    EntryDisposition::Exported => delete_path(entry_2),
  }
}

fn clear_directory(where_: &Path) -> Result<(), Unpublished> {
  let found = listed(where_)?;
  let held = match found {
    Some(held) => held,
    None => return Ok(()),
  };

  for entry in held {
    remove_entry(where_, entry)?;
  }

  Ok(())
}

fn place_forks(
  repository: &Path,
  where_: &Path,
  carried: Vec<String>,
) -> Result<(), Unpublished> {
  for name in carried {
    let relative = RelativePath::new(Path::new(&name)).map_err(Unpublished::InvalidPath)?;

    carry(&repository.join(&relative), &where_.join(&relative))?;
  }

  Ok(())
}

fn write_papers(where_: &Path, written: &str) -> Result<(), Unpublished> {
  let manifest = where_.join(console_repository::MARK);
  write(&manifest, written)?;
  write(&where_.join(papers::FORKS_AT), papers::FORKS)?;

  write(&where_.join(papers::README_AT), papers::README)
}

fn publish(repository: &Path, where_: &Path) -> Result<(), Unpublished> {
  clear_directory(where_)?;

  LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
    where_,
  ))
  .map_err(|fault| Unpublished::Holding(where_.to_path_buf(), fault))?;

  let tracked = tracked_files(repository)?;
  let Ok(carried) = tree::binary_forks(tracked);

  place_forks(repository, where_, carried)?;

  let manifest = where_.join(console_repository::MARK);
  let held = read(&manifest)?;
  let Ok(written) = tree::manifest(&held);

  write_papers(where_, &written)
}

fn carry(source: &Path, target: &Path) -> Result<(), Unpublished> {
  match target.parent() {
    Some(holding) => LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      holding,
    ))
    .map_err(|fault| Unpublished::Holding(holding.to_path_buf(), fault))?,
    None => {}
  }

  let held = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(source),
  )
  .map_err(|fault| Unpublished::Read(source.to_path_buf(), fault))?;

  let about = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(source),
  )
  .map_err(|fault| Unpublished::Read(source.to_path_buf(), fault))?;

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_permissions(
    target,
    &held,
    about.permissions(),
  ))
  .map_err(Unpublished::Unwritten)
}

fn say_missing(missing: &[String]) -> Result<(), Never> {
  for said in missing {
    eprintln!("{said}");
  }

  match missing {
    [] => {}
    [_, ..] => {
      eprintln!("Export privacy check incomplete. Keep this copy local until the check passes.");
    }
  }

  Ok(())
}

fn list_findings(where_: &Path, findings: Vec<(PathBuf, &'static str)>) -> Result<(), Never> {
  for (path, category) in findings {
    let relative = match path.strip_prefix(where_) {
      Ok(relative) => relative,
      Err(_outside_the_copy) => path.as_path(),
    };

    eprintln!("  {} contains {category}", relative.display());
  }

  Ok(())
}

fn say_findings(
  where_: &Path,
  findings: Vec<(PathBuf, &'static str)>,
) -> Result<Option<ExitCode>, Never> {
  Ok(match findings.as_slice() {
    [] => None,
    [_, ..] => {
      eprintln!("The export contains personal identifiers.");
      let Ok(()) = list_findings(where_, findings);

      Some(ExitCode::FAILURE)
    }
  })
}

fn after_privacy(export_only: Presence, missing: &[String]) -> Result<Option<ExitCode>, Never> {
  Ok(match (export_only, missing) {
    (Presence::Present, []) => {
      println!("Export privacy check passed.");

      Some(ExitCode::SUCCESS)
    }
    (Presence::Present, [_, ..]) => Some(ExitCode::FAILURE),
    (Presence::Absent, []) => {
      println!("Export privacy check passed.");

      None
    }
    (Presence::Absent, [_, ..]) => None,
  })
}

fn build_and_test(repository: &Path, where_: &Path) -> Result<ExitCode, Never> {
  let where_it_builds = [(
    "CARGO_TARGET_DIR",
    repository.join("target/published").display().to_string(),
  )];
  let Ok(built) = ran(
    where_,
    Program::Cargo,
    &["build", "--quiet", "--workspace", "--all-features"],
    &where_it_builds,
  );

  match built {
    Passed::No => return Ok(ExitCode::FAILURE),
    Passed::Yes => {}
  }

  let Ok(passed) = ran(
    where_,
    Program::Cargo,
    &["test", "--quiet", "--workspace", "--all-features"],
    &where_it_builds,
  );

  Ok(match passed {
    Passed::Yes => ExitCode::SUCCESS,
    Passed::No => ExitCode::FAILURE,
  })
}

fn check(
  repository: &Path,
  where_: &Path,
  export_only: Presence,
  identifiers: Vec<Watched>,
) -> Result<ExitCode, Unpublished> {
  let report = privacy::scan(repository, where_, identifiers);
  let report_2 = report?;
  let privacy::Report { missing, findings } = report_2;

  let Ok(()) = say_missing(&missing);

  match say_findings(where_, findings) {
    Ok(Some(code)) => return Ok(code),
    Ok(None) => {}
  }

  match after_privacy(export_only, missing.as_slice()) {
    Ok(Some(code)) => return Ok(code),
    Ok(None) => {}
  }

  let Ok(code) = build_and_test(repository, where_);

  Ok(code)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passed {
  Yes,
  No,
}

fn ran(
  where_: &Path,
  program: Program,
  arguments: &[&str],
  told: &[(&str, String)],
) -> Result<Passed, Never> {
  let Ok(mut command) = program.command();

  Ok(
    match console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      command
        .args(arguments)
        .envs(told.iter().map(|(name, value)| (*name, value)))
        .current_dir(where_),
    ) {
      Ok(status) => match status.code() {
        Some(0) => Passed::Yes,
        Some(_) | None => Passed::No,
      },
      Err(fault) => {
        let Ok(name) = program.name();

        eprintln!("{name} would not run: {fault}");
        Passed::No
      }
    },
  )
}

fn descend(where_: &Path, holding: &Path) -> Result<Descend, Never> {
  let at_the_copy = holding.parent() == Some(where_);
  let kept_name = holding
    .file_name()
    .is_some_and(|name| KEPT.iter().any(|keep| std::ffi::OsStr::new(keep) == name));

  Ok(
    match (
      EntryDisposition::from(at_the_copy),
      EntryDisposition::from(kept_name),
    ) {
      (EntryDisposition::Retained, EntryDisposition::Retained) => Descend::Past,
      (EntryDisposition::Exported, _) | (_, EntryDisposition::Exported) => Descend::Into,
    },
  )
}

fn note_path(
  said: &mut Vec<(PathBuf, &'static str)>,
  path: &Path,
  where_: &Path,
  names: &[Watched],
) -> Result<(), Never> {
  let inside_the_copy = match path.strip_prefix(where_) {
    Ok(inside_the_copy) => inside_the_copy,
    Err(_outside_the_copy) => path,
  };
  let Ok(named) = names::leaks(inside_the_copy.as_os_str().as_encoded_bytes(), names);

  match named {
    Some(watched) => said.push((path.to_path_buf(), watched.what)),
    None => {}
  }

  Ok(())
}

fn readable(path: &Path) -> Result<Option<Vec<u8>>, Unpublished> {
  match console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    path,
  )) {
    Ok(bytes) => Ok(Some(bytes)),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::IsADirectory) {
      ::core::cmp::Ordering::Equal => Ok(None),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        Err(Unpublished::Read(path.to_path_buf(), fault))
      }
    },
  }
}

fn note_bytes(
  said: &mut Vec<(PathBuf, &'static str)>,
  path: PathBuf,
  names: &[Watched],
) -> Result<(), Unpublished> {
  let read = readable(&path)?;
  let bytes = match read {
    Some(bytes) => bytes,
    None => return Ok(()),
  };
  let Ok(leaks) = names::leaks(&bytes, names);

  match leaks {
    Some(watched) => said.push((path, watched.what)),
    None => {}
  }

  Ok(())
}

fn files_naming(
  where_: &Path,
  names: &[Watched],
) -> Result<Vec<(PathBuf, &'static str)>, Unpublished> {
  let Ok(listing) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::recursive(where_, |holding| {
      let Ok(answer) = descend(where_, holding);

      answer
    }),
  );
  let mut said = Vec::new();

  for entry in listing {
    let path =
      entry.map_err(|Unlisted { directory, fault }| Unpublished::Read(directory, fault))?;

    let Ok(()) = note_path(&mut said, &path, where_, names);
    note_bytes(&mut said, path, names)?;
  }

  said.sort_by(|(one, _), (other, _)| one.cmp(other));

  Ok(said)
}

fn tracked_files(repository: &Path) -> Result<Vec<String>, Unpublished> {
  let names = console_repository::tracked::LocalPrograms::run(tracked(repository))
    .map_err(Unpublished::Untracked)?;

  names
    .into_iter()
    .map(|name| match name.to_str() {
      Some(said) => Ok(said.to_string()),
      None => Err(Unpublished::NotAName(name)),
    })
    .collect()
}

fn read(path: &Path) -> Result<String, Unpublished> {
  console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(
    path,
  ))
  .map_err(|fault| Unpublished::Read(path.to_path_buf(), fault))
}

fn write(path: &Path, body: &str) -> Result<(), Unpublished> {
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    path,
    body.as_bytes(),
  ))
  .map_err(Unpublished::Unwritten)
}

enum DirectoryKind {
  Directory,
  Other,
}

impl ::core::convert::From<bool> for DirectoryKind {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Directory,
      false => Self::Other,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;

  fn somewhere(named: &str) -> Result<PathBuf, Box<dyn Error>> {
    let fresh = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("publish-{named}")),
    )?;
    let at = fresh.join("ada").join("copy");

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(&at))?;

    Ok(at)
  }

  fn planted(copy: &Path) -> Result<(), Box<dyn Error>> {
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &copy.join("clean.txt"),
      b"nothing of anyone",
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &copy.join("picture.png"),
      &[0x89, b'P', 0xff, b'/', b'A', b'D', b'A', b'/', 0x00],
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(
      copy.join("Ada-things"),
    ))?;
    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &copy.join("Ada-things/empty"),
      b"",
    ))?;

    Ok(())
  }

  #[test]
  fn every_file_and_every_path_in_the_copy_is_read_and_nothing_above_it()
  -> Result<(), Box<dyn Error>> {
    let copy = somewhere("walk")?;
    let names = vec![Watched {
      name: "ada".to_string(),
      what: "someone",
    }];

    planted(&copy)?;

    let found = files_naming(&copy, &names)?;
    let said: Vec<String> = found
      .iter()
      .map(|(path, _)| match path.strip_prefix(&copy) {
        Ok(relative) => relative.display().to_string(),
        Err(_outside) => path.display().to_string(),
      })
      .collect();

    assert_eq!(said, vec!["Ada-things", "Ada-things/empty", "picture.png"]);

    check_parent(&copy)
  }

  #[cfg(test)]
  fn check_parent(copy: &PathBuf) -> Result<(), Box<dyn Error>> {
    let above = copy
      .parent()
      .and_then(Path::parent)
      .ok_or("above the copy")?;
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      above,
    ))?;

    Ok(())
  }
}
