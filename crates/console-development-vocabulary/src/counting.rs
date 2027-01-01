//! Every word this tree writes for itself, counted, with where to find it.
//!
//! A word arrives in three shapes and they are one vocabulary: an identifier,
//! the `//!` head above it, and the README that tours both. So all three are
//! read into the same count, and the split between a name and a sentence is
//! not a split this crate keeps. The documentation that argues for them is in
//! Orbit and is not read: a gate holds what is in the tree it gates, and a
//! count that reached for a server would go red whenever the server was away.
//!
//! An identifier is taken apart the way a reader takes it apart -- on the
//! underscores and at the capitals -- because `unpressed_yet` is two words and
//! `ByAPress` is three, and a count of whole identifiers would say every one of
//! them exactly once and measure nothing.
//!
//! What is dropped is what someone else said. A string literal is stripped
//! before the identifiers are taken, because a `hyprctl` argument, a CSS
//! property and a `.desktop` key are quotations rather than this desktop's
//! words, and a vocabulary that counted them would be a list of every program
//! on the machine. The stripping is done a line at a time on the quote, so the
//! inside of a literal that spans lines is read as code; it is prose in there
//! either way, and the floor under [`crate::A_HABIT`] is what absorbs the rest.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_computer_concepts::Equality;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_directory_listing::{Descend, Directories};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted};

use crate::{PerMillion, Uses};

#[derive(Debug)]
pub enum Unread {
  Listing(PathBuf, std::io::Error),
  Reading(PathBuf, std::io::Error),
}

impl fmt::Display for Unread {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unread::Listing(at, fault) => write!(to, "{}: {fault}", at.display()),
      Unread::Reading(at, fault) => write!(to, "{}: {fault}", at.display()),
    }
  }
}

impl std::error::Error for Unread {}

#[derive(Debug, Clone, Default)]
pub struct Written {
  pub uses: Uses,

  pub written_in: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Counted {
  pub words: BTreeMap<String, Written>,

  pub total: Uses,
}

impl Counted {
  pub fn per_million(&self, uses: Uses) -> Result<PerMillion, Never> {
    let Ok(many) = uses.0.float();
    let Ok(whole) = self.total.0.max(1).float();

    Ok(PerMillion(many / whole * A_MILLION))
  }
}

const A_MILLION: f64 = 1_000_000.0;

pub const CRATES: &str = "crates";

pub const README: &str = "README.md";

const RUST: &str = "rs";

const TARGET: &str = "target";

const HEAD: &str = "//";

const FENCE: &str = "```";

const QUOTE: char = '"';

const SPAN: char = '`';

const UNDER: char = '_';

const SHORTEST: u32 = 3;

#[must_use = "this effect does nothing until it is run"]
pub fn count<Files: FileSystem, DirectoryService: Directories>(
  root: &Path,
) -> impl Effect<Counted, Unread, (Files, DirectoryService)> {
  move |(files, directories): &mut (Files, DirectoryService)| {
    count_sources(root, files, directories)
  }
}

fn count_sources(
  root: &Path,
  files: &mut impl FileSystem,
  directories: &impl Directories,
) -> Result<Counted, Unread> {
  let code = source_paths(&root.join(CRATES), files, directories)?;
  let readme = root.join(README);
  let mut held = Counted::default();

  for at in code {
    let said = read(&at, files)?;
    let Ok(words) = words_of_code(&said);
    let Ok(named) = relative_name(Top(root), &at);

    let Ok(()) = add_words(&mut held, &words, &named);
  }

  let said = match read(&readme, files) {
    Ok(text) => text,
    Err(Unread::Reading(path, fault)) => {
      match Equality::from(fault.kind() == std::io::ErrorKind::NotFound) {
        Equality::Equal => read(
          &root.join("crates/console-manifest-publish/papers/archive-guide.md"),
          files,
        )?,
        Equality::Unequal => return Err(Unread::Reading(path, fault)),
      }
    }
    Err(fault) => return Err(fault),
  };
  let Ok(words) = words_of_prose(&said);
  let Ok(named) = relative_name(Top(root), &readme);

  let Ok(()) = add_words(&mut held, &words, &named);

  Ok(held)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Top<'a>(pub &'a Path);

fn relative_name(top: Top<'_>, at: &Path) -> Result<String, Never> {
  Ok(match at.strip_prefix(top.0) {
    Ok(under) => under.display().to_string(),
    Err(_a_path_from_outside_the_tree) => at.display().to_string(),
  })
}

fn read(at: &Path, files: &mut impl FileSystem) -> Result<String, Unread> {
  filesystem::read_text(at)
    .run(files)
    .map_err(|fault| Unread::Reading(at.to_path_buf(), fault))
}

fn add_words(into: &mut Counted, words: &[String], at: &str) -> Result<(), Never> {
  for word in words {
    let held = into.words.entry(word.clone()).or_default();

    held.uses = Uses(held.uses.0.within_limits_add(1));

    let _ = held.written_in.insert(at.to_string());

    into.total = Uses(into.total.0.within_limits_add(1));
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Walk {
  Into,
  Past,
}

impl From<bool> for Walk {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Past,
      false => Self::Into,
    }
  }
}

fn walk_decision(at: &Path) -> Result<Walk, Never> {
  Ok(match at.file_name().and_then(OsStr::to_str) {
    Some(named) => match Walk::from(named == TARGET) {
      Walk::Past => Walk::Past,
      Walk::Into => Walk::from(named.starts_with('.')),
    },
    None => Walk::Past,
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn under<Files: FileSystem, DirectoryService: Directories>(
  root: &Path,
) -> impl Effect<Vec<PathBuf>, Unread, (Files, DirectoryService)> {
  move |(files, directories): &mut (Files, DirectoryService)| {
    source_paths(root, files, directories)
  }
}

fn source_paths(
  root: &Path,
  files: &mut impl FileSystem,
  mut directories: &impl Directories,
) -> Result<Vec<PathBuf>, Unread> {
  let Ok(listing) = console_operating_system_directory_listing::recursive(root, |at| {
    let Ok(walk) = walk_decision(at);

    match walk {
      Walk::Into => Descend::Into,
      Walk::Past => Descend::Past,
    }
  })
  .run(&mut directories);
  let mut found = Vec::new();

  for entry in listing {
    let at = entry.map_err(|unlisted| Unread::Listing(unlisted.directory, unlisted.fault))?;

    match Equality::from(at.extension().and_then(OsStr::to_str) == Some(RUST)) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let metadata = filesystem::metadata(&at)
      .run(files)
      .map_err(|fault| Unread::Listing(at.clone(), fault))?;

    match DirectoryKind::from(metadata.is_dir()) {
      DirectoryKind::Directory => {}
      DirectoryKind::Other => found.push(at),
    }
  }

  found.sort();

  Ok(found)
}

pub fn words_of_code(said: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();

  for line in said.lines() {
    match PrefixMatch::from(line.trim_start().starts_with(HEAD)) {
      PrefixMatch::Found => {
        let Ok(words) = words_of_a_sentence(line);

        found.extend(words);
      }

      PrefixMatch::NotFound => {
        for part in line.split(QUOTE).step_by(2) {
          let Ok(words) = identifiers(part);

          found.extend(words);
        }
      }
    }
  }

  Ok(found)
}

pub fn words_of_prose(said: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();
  let mut fenced = Fenced::No;

  for line in said.lines() {
    match PrefixMatch::from(line.trim_start().starts_with(FENCE)) {
      PrefixMatch::Found => {
        let Ok(()) = words_of_prose_for_line(&mut fenced);
      }

      PrefixMatch::NotFound => match fenced {
        Fenced::No => {
          let Ok(words) = words_of_a_sentence(line);

          found.extend(words);
        }
        Fenced::Yes => {}
      },
    }
  }

  Ok(found)
}

fn words_of_prose_for_line(fenced: &mut Fenced) -> Result<(), Never> {
  *fenced = match *fenced {
    Fenced::No => Fenced::Yes,
    Fenced::Yes => Fenced::No,
  };
  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fenced {
  Yes,
  No,
}

pub fn words_of_a_sentence(line: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();

  for part in line.split(SPAN).step_by(2) {
    let said = part.split(|letter: char| !letter.is_alphabetic());

    found.extend(said.flat_map(|word| {
      let Ok(kept) = countable_word(&word.to_lowercase());

      kept
    }));
  }

  Ok(found)
}

pub fn identifiers(said: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();
  let runs =
    said.split(|letter: char| !matches!(letter, 'a'..='z' | 'A'..='Z' | '0'..='9' | UNDER));

  for run in runs {
    let Ok(words) = split(run);

    found.extend(words);
  }

  Ok(found)
}

pub fn split(said: &str) -> Result<Vec<String>, Never> {
  let mut found = Vec::new();
  let mut held = String::new();

  for letter in said.chars() {
    let Ok(starting) = word_start(&held, letter);

    match starting {
      Starting::Yes => {
        found.push(std::mem::take(&mut held));
      }
      Starting::No => {}
    }

    match Equality::from(letter == UNDER) {
      Equality::Equal => {
        found.push(std::mem::take(&mut held));
      }
      Equality::Unequal => held.push(letter.to_ascii_lowercase()),
    }
  }

  found.push(held);

  Ok(
    found
      .into_iter()
      .flat_map(|word| {
        let Ok(kept) = countable_word(&word);

        kept
      })
      .collect(),
  )
}

enum Countability {
  Counted,
  Skipped,
}

impl From<bool> for Countability {
  fn from(counted: bool) -> Self {
    match counted {
      true => Self::Counted,
      false => Self::Skipped,
    }
  }
}

fn countable_word(word: &str) -> Result<Option<String>, Never> {
  let Ok(long) = fitted::<_, u32>(word.len());
  let countable = match Countability::from(long >= SHORTEST) {
    Countability::Counted => {
      Countability::from(word.chars().all(|letter| letter.is_ascii_alphabetic()))
    }
    Countability::Skipped => Countability::Skipped,
  };

  Ok(match countable {
    Countability::Counted => Some(word.to_string()),
    Countability::Skipped => None,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starting {
  Yes,
  No,
}

impl From<bool> for Starting {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::No,
      false => Self::Yes,
    }
  }
}

fn word_start(held: &str, letter: char) -> Result<Starting, Never> {
  Ok(match letter {
    'A'..='Z' => match held.chars().last() {
      Some(last) => Starting::from(last.is_ascii_uppercase()),
      None => Starting::No,
    },
    _ => Starting::No,
  })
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

enum PrefixMatch {
  Found,
  NotFound,
}

impl ::core::convert::From<bool> for PrefixMatch {
  fn from(prefix_matches: bool) -> Self {
    match prefix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}
