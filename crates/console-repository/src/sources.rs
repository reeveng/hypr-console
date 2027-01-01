//! The tree's own Rust sources, read for the rules a compiler will not hold.
//!
//! Some of what this workspace holds itself to is about where a thing is
//! written rather than what it does: an icon named only through the enum, a
//! program named only through its variant, a `Child` in one crate. None of it
//! is a type error anywhere, so each is a test that reads the tree, and those
//! tests had each written the same recursive walk to find the files and the
//! same look either side of a word to find it. The walk is here once.
//!
//! What a file is taken to be is the compiler's answer, not a guess: a file
//! ending `.rs` in a Cargo source directory, or the crate's build script. What
//! is left out is the caller's question: the test asking, and the one file or
//! crate that is allowed to say the word. A rule about a long-running program
//! reads `src` alone and walks it with `under`.

use console_core_arithmetic::WithinLimitsAdd;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_operating_system_directory_listing::{Descend, Directories, LocalDirectories};
use console_core_never::Never;

use console_operating_system_relative_paths::RelativePath;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word<'a>(pub &'a str);

pub const COMPILED: [&str; 4] = ["src", "tests", "examples", "benches"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spelled {
  Yes,
  No,
}

impl From<bool> for Spelled {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[doc = "Only target selectors and native adapters may inspect the operating system."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformRole {
  Independent,
  Adapter,
}

impl PlatformRole {
  #[doc = "Distribution names select build presets and cannot select implementations."]
  pub fn permits(self, name: &str) -> Result<Option<()>, Never> {
    Ok(match name {
      "consoleos" | "consoleos-test" | "cachyos" | "nixos" | "omarchy" => None,
      "target_os" | "target_family" | "target_vendor" | "target_env" | "unix" | "windows"
      | "linux" | "macos" | "android" | "ios" | "uefi" => match self {
        Self::Adapter => Some(()),
        Self::Independent => None,
      },
      _ => Some(()),
    })
  }

  pub fn of(package: &str) -> Result<Self, Never> {
    match package.strip_prefix("console-operating-system-") {
      Some(service) => Self::operating_system(service),
      None => Ok(Self::Independent),
    }
  }

  fn operating_system(service: &str) -> Result<Self, Never> {
    Ok(match service {
      "hosted"
      | "unified-extensible-firmware-interface"
      | "calendar-local"
      | "files-local"
      | "process-supervision-local"
      | "processor-budget-local"
      | "wall-clock-local"
      | "standard-library-processor-budget"
      | "standard-library-wall-clock"
      | "atomic-writes"
      | "signals"
      | "audio"
      | "dependency-check"
      | "descriptors"
      | "error-numbers"
      | "error-reporting"
      | "error-upload"
      | "fonts"
      | "kernel-compute"
      | "palette"
      | "processes"
      | "randomness" => Self::Adapter,
      _ => match service.split('-').next() {
        Some("linux" | "macos" | "unix" | "windows") => Self::Adapter,
        Some(_) | None => Self::Independent,
      },
    })
  }
}

pub struct LocalSources;

impl LocalSources {
  pub fn run<Value, Error>(
    effect: impl Effect<Value, Error, (LocalFiles, LocalDirectories)>,
  ) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<(LocalFiles, LocalDirectories), Error, ()> {
    |_: &mut ()| Ok((LocalFiles, LocalDirectories))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn under<Files: FileSystem, DirectoryService: Directories>(
  at: &Path,
) -> impl Effect<Vec<PathBuf>, Never, (Files, DirectoryService)> {
  move |(files, directories): &mut (Files, DirectoryService)| collect(at, files, directories)
}

fn collect(
  at: &Path,
  files: &mut impl FileSystem,
  mut directories: &impl Directories,
) -> Result<Vec<PathBuf>, Never> {
  let Ok(listing) = console_operating_system_directory_listing::recursive(at, |path| {
    match path.file_name().and_then(std::ffi::OsStr::to_str) {
      Some("target" | ".git") => Descend::Past,
      Some(_) | None => Descend::Into,
    }
  })
  .run(&mut directories);
  let mut found = Vec::new();

  for path in listing.flat_map(Result::ok) {
    let directory = filesystem::metadata(&path)
      .run(files)
      .is_ok_and(|metadata| metadata.is_dir());
    let extension = path.extension().and_then(|ending| ending.to_str());

    match (directory.then_some(()), extension) {
      (None, Some("rs")) => found.push(path),
      (Some(()), _) | (None, Some(_) | None) => {}
    }
  }

  found.sort();

  Ok(found)
}

#[must_use = "this effect does nothing until it is run"]
pub fn of_every_crate<'request, Files: FileSystem, DirectoryService: Directories>(
  root: &'request Path,
  leaving_out: &'request [&'request Path],
) -> impl Effect<Vec<PathBuf>, Never, (Files, DirectoryService)> + 'request {
  move |(files, directories): &mut (Files, DirectoryService)| {
    collect_crates(root, leaving_out, files, directories)
  }
}

fn collect_crates(
  root: &Path,
  leaving_out: &[&Path],
  files: &mut impl FileSystem,
  directories: &impl Directories,
) -> Result<Vec<PathBuf>, Never> {
  let mut found = Vec::new();

  let crates = match filesystem::read_directory(root.join("crates")).run(files) {
    Ok(crates) => crates,
    Err(_nothing_there) => return Ok(found),
  };

  for crate_ in crates.flatten().map(|entry| entry.path()) {
    let Ok(()) = collect_crate(&crate_, files, directories, &mut found);
  }

  for out in leaving_out {
    found.retain(|at| !at.starts_with(out));
  }

  found.sort();

  Ok(found)
}

fn collect_crate(
  root: &Path,
  files: &mut impl FileSystem,
  directories: &impl Directories,
  found: &mut Vec<PathBuf>,
) -> Result<(), Never> {
  let build_script = root.join("build.rs");
  let script = match filesystem::metadata(&build_script).run(files) {
    Ok(metadata) => metadata.is_file().then_some(build_script),
    Err(_unavailable_script) => None,
  };
  found.extend(script);

  for directory in COMPILED {
    let relative = match RelativePath::new(Path::new(directory)) {
      Ok(relative) => relative,
      Err(_directory_outside_crate) => continue,
    };
    let Ok(inside) = collect(&root.join(relative), files, directories);

    found.extend(inside);
  }

  Ok(())
}

pub fn spells(said: &str, word: Word<'_>) -> Result<Spelled, Never> {
  let Word(word_2) = word;
  let is_a_name_letter = |letter: char| match letter {
    '_' => true,
    _ => letter.is_alphanumeric(),
  };

  let found = said.match_indices(word_2).any(|(at, _)| {
    let before = said
      .get(..at)
      .and_then(|earlier| earlier.chars().next_back());
    let after = said
      .get(at.within_limits_add(word_2.len())..)
      .and_then(|rest| rest.chars().next());

    ![before, after].into_iter().flatten().any(is_a_name_letter)
  });

  Ok(Spelled::from(found))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_word_inside_a_longer_name_is_not_that_word() {
    assert_eq!(spells("let children = 1;", Word("Child")), Ok(Spelled::No));
    assert_eq!(
      spells("Icon::HomeScreen", Word("Icon::Home")),
      Ok(Spelled::No)
    );
    assert_eq!(spells("MyIcon::Home", Word("Icon::Home")), Ok(Spelled::No));
  }

  #[test]
  fn a_word_with_anything_but_a_name_either_side_is_spelled() {
    assert_eq!(
      spells("icons::Icon::Home)", Word("Icon::Home")),
      Ok(Spelled::Yes)
    );
    assert_eq!(spells("Child", Word("Child")), Ok(Spelled::Yes));
  }

  #[test]
  fn the_walk_finds_this_file() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let Ok(found) = LocalSources::run(under(&here.join("src")));

    assert!(found.contains(&here.join("src/sources.rs")));
  }
}
