//! An empty directory this process can work in.
//!
//! Crate after crate wanted one, for a test or for a check, and each wrote the
//! same four lines: the machine's temporary directory, a name with the process
//! id in it, whatever an earlier run with that id left there thrown away, and
//! the directory made again. The copies differed only in whether a directory
//! that would not empty was a fault or was ignored, and ignoring it hands the
//! test a directory with somebody else's files already in it.
//!
//! A caller supplies one nonempty filename, never a path. Empty names, dot
//! components, separators and NUL bytes are refused before anything is removed
//! or made. Only the checked, process-qualified name is joined to the temporary
//! directory, so a caller's label cannot select a directory outside it.
//!
//! Nothing here removes the directory afterwards. A test that fails leaves its
//! directory behind to be read, which is the case worth keeping, and the next
//! run with the same id starts from nothing anyway.

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_core_randomness::{Claim, SystemRandomness, Uuid, reserve_identifier};

#[derive(Debug)]
pub enum Unmade {
  InvalidName(String),
  Emptying(PathBuf, std::io::Error),
  Making(PathBuf, std::io::Error),
}

impl fmt::Display for Unmade {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unmade::InvalidName(named) => write!(
        to,
        "temporary directory name {named:?} must be a nonempty filename other than . or .., without a slash or NUL byte"
      ),
      Unmade::Emptying(at, fault) => write!(to, "could not empty {}: {fault}", at.display()),
      Unmade::Making(at, fault) => write!(to, "could not make {}: {fault}", at.display()),
    }
  }
}

impl std::error::Error for Unmade {}

struct DirectoryName(String);

impl DirectoryName {
  fn new(named: &str, process: u32) -> Result<Self, Unmade> {
    match (named, named.split_once(['/', '\0'])) {
      ("" | "." | "..", _) | (_, Some(_)) => Err(Unmade::InvalidName(named.to_string())),
      (_name, None) => Ok(Self(format!("console-{named}-{process}"))),
    }
  }

  fn with_suffix(&self, suffix: &Uuid<DirectoryName>) -> Result<Self, Never> {
    Ok(Self(format!("{}-{suffix:032x}", self.0)))
  }
}

impl AsRef<Path> for DirectoryName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

#[doc = "The remote migration uses this persistent template with `mktemp -d` to make a private attic."]
pub const fn migration_attic_template() -> Result<&'static str, Never> {
  Ok("/var/tmp/console-migration-XXXXXXXXXX")
}

pub use console_core_state_machine::portable::Effect;

pub trait TemporaryDirectories {
  fn configured_root(&mut self) -> Result<Option<PathBuf>, Never>;

  fn fresh(&mut self, named: &str) -> Result<PathBuf, Unmade>;

  fn private(&mut self, named: &str) -> Result<PathBuf, Unmade>;

  fn private_under(&mut self, root: &Path, named: &str) -> Result<PathBuf, Unmade>;
}

pub struct LocalTemporaryDirectories;

impl LocalTemporaryDirectories {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl TemporaryDirectories for LocalTemporaryDirectories {
  fn configured_root(&mut self) -> Result<Option<PathBuf>, Never> {
    configured_root_locally()
  }

  fn fresh(&mut self, named: &str) -> Result<PathBuf, Unmade> {
    make_fresh(named)
  }

  fn private(&mut self, named: &str) -> Result<PathBuf, Unmade> {
    make_private(named)
  }

  fn private_under(&mut self, root: &Path, named: &str) -> Result<PathBuf, Unmade> {
    make_private_under(root, named)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn configured_root<DirectoryService: TemporaryDirectories>()
-> impl Effect<Option<PathBuf>, Never, DirectoryService> {
  DirectoryService::configured_root
}

#[must_use = "this effect does nothing until it is run"]
pub fn fresh<DirectoryService: TemporaryDirectories>(
  named: &str,
) -> impl Effect<PathBuf, Unmade, DirectoryService> {
  move |directories: &mut DirectoryService| directories.fresh(named)
}

#[must_use = "this effect does nothing until it is run"]
pub fn private<DirectoryService: TemporaryDirectories>(
  named: &str,
) -> impl Effect<PathBuf, Unmade, DirectoryService> {
  move |directories: &mut DirectoryService| directories.private(named)
}

#[must_use = "this effect does nothing until it is run"]
pub fn private_under<DirectoryService: TemporaryDirectories>(
  root: &Path,
  named: &str,
) -> impl Effect<PathBuf, Unmade, DirectoryService> {
  move |directories: &mut DirectoryService| directories.private_under(root, named)
}

#[must_use = "this effect does nothing until it is run"]
pub fn create_private(at: &Path) -> impl Effect<(), std::io::Error, LocalTemporaryDirectories> {
  move |_: &mut LocalTemporaryDirectories| {
    let Ok(builder) = console_operating_system_files_local::private_directory_builder();

    builder.create(at)
  }
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "this crate provides the configured temporary directory for callers with their own fallback"
  )
)]
fn configured_root_locally() -> Result<Option<PathBuf>, Never> {
  Ok(std::env::var_os("TMPDIR").map(PathBuf::from))
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "the machine's temporary directory and this process's id are what make the directory this process's own, and reading them is the whole of this crate"
  )
)]
fn make_fresh(named: &str) -> Result<PathBuf, Unmade> {
  let name = DirectoryName::new(named, std::process::id())?;
  let at = std::env::temp_dir().join(name);

  match std::fs::remove_dir_all(&at) {
    Ok(()) => {}
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        return Err(Unmade::Emptying(at, fault));
      }
    },
  }

  make_create_dir_all(at)
}

fn make_create_dir_all(at: PathBuf) -> Result<PathBuf, Unmade> {
  match std::fs::create_dir_all(&at) {
    Ok(()) => Ok(at),
    Err(fault) => Err(Unmade::Making(at, fault)),
  }
}

#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "this filesystem boundary chooses the temporary root and owns the decision to obtain a fresh directory"
  )
)]
fn make_private(named: &str) -> Result<PathBuf, Unmade> {
  make_private_under(&std::env::temp_dir(), named)
}

fn make_private_under(root: &Path, named: &str) -> Result<PathBuf, Unmade> {
  let name = DirectoryName::new(named, std::process::id())?;
  make_private_directory_builder(root, &name)
}

fn make_private_directory_builder(root: &Path, name: &DirectoryName) -> Result<PathBuf, Unmade> {
  let Ok(builder) = console_operating_system_files_local::private_directory_builder();

  let id = reserve_identifier(&mut SystemRandomness, |candidate| {
    let Ok(qualified) = name.with_suffix(candidate);
    let directory = root.join(qualified);

    match builder.create(&directory) {
      Ok(()) => Ok(Claim::Reserved),
      Err(fault) => match fault.kind().cmp(&ErrorKind::AlreadyExists) {
        std::cmp::Ordering::Equal => Ok(Claim::Occupied),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
      },
    }
  })
  .map_err(|fault| Unmade::Making(root.to_path_buf(), fault))?;
  let Ok(qualified) = name.with_suffix(&id);
  Ok(root.join(qualified))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_files_local::{read_directory, remove_empty_directory};

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_directory_is_made_and_is_empty() -> Result<(), Failure> {
    let at = LocalTemporaryDirectories::run(fresh("temporary-made"))?;
    let inside = read_directory(&at)?;

    assert_eq!(inside.count(), 0);

    Ok(())
  }

  #[test]
  fn what_an_earlier_run_left_is_gone() -> Result<(), Failure> {
    let at = LocalTemporaryDirectories::run(fresh("temporary-again"))?;

    std::fs::create_dir(at.join("left"))?;

    let again = LocalTemporaryDirectories::run(fresh("temporary-again"))?;
    let inside = read_directory(&again)?;

    assert_eq!(again, at);
    assert_eq!(inside.count(), 0);

    Ok(())
  }

  #[test]
  fn two_names_are_two_directories() -> Result<(), Failure> {
    let one = LocalTemporaryDirectories::run(fresh("temporary-one"))?;
    let other = LocalTemporaryDirectories::run(fresh("temporary-other"))?;

    assert_ne!(one, other);

    Ok(())
  }

  #[test]
  fn a_name_that_is_not_one_filename_is_refused() {
    for named in [
      "",
      ".",
      "..",
      "/absolute",
      "child/nested",
      "../escape",
      "x/../../escape",
      "x\0y",
    ] {
      assert!(
        matches!(
          LocalTemporaryDirectories::run(fresh(named)),
          Err(Unmade::InvalidName(_invalid_name))
        ),
        "{named:?}"
      );
    }
  }

  #[test]
  fn a_name_cannot_empty_another_directory_by_climbing_out_of_its_prefix() -> Result<(), Failure>
  {
    let prefix = LocalTemporaryDirectories::run(fresh("temporary-prefix"))?;
    let protected = LocalTemporaryDirectories::run(fresh("temporary-protected"))?;
    let kept = protected.join("kept");

    std::fs::create_dir(&kept)?;

    let named = format!(
      "temporary-prefix-{}/../console-temporary-protected",
      std::process::id()
    );
    let refused = LocalTemporaryDirectories::run(fresh(&named));

    let contents = read_directory(&kept)?;
    let prefix_contents = read_directory(&prefix)?;

    assert!(matches!(&refused, Err(_invalid_name)), "{refused:?}");
    assert_eq!(contents.count(), 0);
    assert_eq!(prefix_contents.count(), 0);

    Ok(())
  }

  #[test]
  fn a_filename_can_contain_unicode_and_spaces() -> Result<(), Failure> {
    let at = LocalTemporaryDirectories::run(fresh("temporary-été 空"))?;
    let inside = read_directory(&at)?;

    assert_eq!(inside.count(), 0);

    Ok(())
  }

  #[test]
  fn private_directories_keep_the_label_and_use_distinct_names() -> Result<(), Failure> {
    let first = LocalTemporaryDirectories::run(private("temporary-été 空"))?;
    let second = LocalTemporaryDirectories::run(private("temporary-été 空"))?;

    assert_ne!(first, second);
    assert_eq!(first.parent(), second.parent());
    assert!(
      first
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("console-temporary-été 空-"))
    );

    remove_empty_directory(&first)?;
    remove_empty_directory(&second)?;

    Ok(())
  }
}
