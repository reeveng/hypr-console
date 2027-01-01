//! Provision the package's system Nix daemon during Console installation.

use std::cmp::Ordering;
use std::fs::Metadata;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, Reader, Writer};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_package_manager::user::NixService;

use crate::machine::{self, Ran};
use crate::unapplied::Unapplied;

const CONF: &str = "/etc/nix/nix.conf";
const FEATURES: &str = "extra-experimental-features = nix-command flakes";
pub const SOCKET: &str = "nix-daemon.socket";
const DAEMON_SETUP: &str = "nix-daemon.conf";

const STATE_DIRECTORIES: &[&str] = &[
  "/nix",
  "/nix/var",
  "/nix/var/nix",
  "/nix/var/nix/db",
  "/nix/var/nix/daemon-socket",
  "/nix/var/nix/gcroots",
  "/nix/var/nix/profiles",
];

const DATABASE_FILES: &[&str] = &[
  "/nix/var/nix/db/db.sqlite",
  "/nix/var/nix/db/db.sqlite-journal",
  "/nix/var/nix/db/db.sqlite-shm",
  "/nix/var/nix/db/db.sqlite-wal",
  "/nix/var/nix/db/big-lock",
  "/nix/var/nix/db/schema",
];

#[derive(Clone, Copy)]
enum StatePath {
  Directory,
  DatabaseFile,
  Store,
}

#[must_use = "this effect does nothing until it is run"]
pub fn setup<
  Files: FileSystem + Reader + Writer,
  Commands: machine::Commands,
  Nix: NixService,
>() -> impl Effect<(), Unapplied, (Files, Commands, Nix)> {
  |(files, commands, nix): &mut (Files, Commands, Nix)| {
    validate_store(files)?;
    configure_features(Path::new(CONF), files)?;
    checked(Program::SystemdSysusers, &[DAEMON_SETUP], commands)?;
    checked(
      Program::SystemdTmpfiles,
      &["--create", DAEMON_SETUP],
      commands,
    )?;
    checked(
      Program::Systemctl,
      &["--system", "enable", "--now", SOCKET],
      commands,
    )?;

    console_package_manager::user::check_daemon_store()
      .run(nix)
      .map_err(|fault| Unapplied::NixSetup {
        command: String::from("nix --store daemon store info"),
        diagnostic: fault.to_string(),
      })
  }
}

fn validate_store(files: &mut impl FileSystem) -> Result<(), Unapplied> {
  for directory in STATE_DIRECTORIES {
    check_path(Path::new(directory), StatePath::Directory, files)?;
  }

  check_path(Path::new("/nix/store"), StatePath::Store, files)?;

  for file in DATABASE_FILES {
    check_path(Path::new(file), StatePath::DatabaseFile, files)?;
  }

  Ok(())
}

fn check_path(at: &Path, kind: StatePath, files: &mut impl FileSystem) -> Result<(), Unapplied> {
  let metadata = match filesystem::link_metadata(at).run(files) {
    Ok(metadata) => metadata,
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      Ordering::Equal => return Ok(()),
      Ordering::Less | Ordering::Greater => return Err(Unapplied::Read(at.to_path_buf(), fault)),
    },
  };
  let Ok(protected) = protection(&metadata, kind);

  check_ownership(at, protected)
}

fn check_ownership(at: &Path, protected: Protection) -> Result<(), Unapplied> {
  match protected {
    Protection::Root => Ok(()),
    Protection::Other => Err(Unapplied::NixStoreOwnership(at.to_path_buf())),
  }
}

enum Protection {
  Root,
  Other,
}

fn protection(metadata: &Metadata, kind: StatePath) -> Result<Protection, Never> {
  let mode = metadata.mode();
  let writable = mode & 0o022;
  let sticky = mode & 0o1000;
  let file_type = metadata.file_type();

  Ok(
    match (
      metadata.uid(),
      kind,
      file_type.is_dir(),
      file_type.is_file(),
      writable,
      sticky,
    ) {
      (0, StatePath::Directory | StatePath::Store, true, _, 0, _)
      | (0, StatePath::DatabaseFile, _, true, 0, _)
      | (0, StatePath::Store, true, _, 0o020, 0o1000) => Protection::Root,
      _ => Protection::Other,
    },
  )
}

fn configure_features(at: &Path, files: &mut (impl Reader + Writer)) -> Result<(), Unapplied> {
  let existing = console_operating_system_atomic_writes::read_text(at).run(files);
  let text = existing.map_err(|fault| Unapplied::Read(at.to_path_buf(), fault))?;
  let Ok(replacement) = with_features(&text);

  match replacement {
    Some(updated) => console_operating_system_atomic_writes::whole(at, updated.as_bytes())
      .run(files)
      .map_err(|fault| Unapplied::Saving(at.display().to_string(), fault)),
    None => Ok(()),
  }
}

fn with_features(text: &str) -> Result<Option<String>, Never> {
  match text.trim_end().lines().next_back().map(str::trim) {
    Some(FEATURES) => return Ok(None),
    Some(_) | None => {}
  }

  let separator = match text.as_bytes().last() {
    Some(b'\n') | None => "",
    Some(_) => "\n",
  };

  Ok(Some(format!("{text}{separator}{FEATURES}\n")))
}

fn checked(
  program: Program,
  arguments: &[&str],
  commands: &mut impl machine::Commands,
) -> Result<(), Unapplied> {
  let Ok(mut command) = program.command();
  let Ok(output) = machine::capture(command.args(arguments)).run(commands);

  match output.ran {
    Ran::Fine => Ok(()),
    Ran::Badly => {
      let Ok(name) = program.name();
      let invoked = format!("{name} {}", arguments.join(" "));

      Err(Unapplied::NixSetup {
        command: invoked,
        diagnostic: output.said,
      })
    }
  }
}

#[cfg(test)]
mod tests {
  use console_operating_system_atomic_writes::LocalFiles;
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  use super::*;

  #[test]
  fn adding_features_preserves_the_local_configuration_and_can_be_retried() {
    let before = "# configured here\nexperimental-features = fetch-tree\nmax-jobs = 2";
    let after = format!("{before}\n{FEATURES}\n");

    assert_eq!(with_features(before), Ok(Some(after.clone())));
    assert_eq!(with_features(&after), Ok(None));
  }

  #[test]
  fn store_validation_rejects_a_symbolic_link_and_allows_an_absent_path()
  -> Result<(), Box<dyn std::error::Error>> {
    let directory = LocalTemporaryDirectories::run(private("nix-store-link"))?;
    let at = directory.join("store");
    let mut files = LocalFiles;
    check_path(&at, StatePath::Store, &mut files)?;
    filesystem::symbolic_link(&directory, &at).run(&mut files)?;

    assert!(matches!(
      check_path(&at, StatePath::Store, &mut files),
      Err(Unapplied::NixStoreOwnership(rejected)) if rejected == at
    ));

    Ok(())
  }
}
