//! Reading the tree's own sources, for the rules a compiler will not hold.
//!
//! Some of what this workspace holds itself to is about where a thing is
//! written rather than what it does: a `Child` is named in one crate, and where
//! a person's home is is asked in one. Neither is a type error anywhere, so
//! each is a test that reads the tree, and they read it the same way -- every
//! `src` file in every crate but the ones excused, with the comments taken off
//! so that arguing about a rule in prose cannot break it. That reading is here
//! and each test spells only its own word and its own excuses.
//!
//! `naming` is for a word and `files_containing` is for a path. A word has an edge:
//! `Child` is not `Children`, so what is on either side of it is looked at. A
//! path has none -- what follows `.config/console/` is the filename, which is
//! exactly what the rule does not care about -- so the two spellings that end
//! one are looked for whole instead, a directory that goes on and a directory
//! that stops.
//!
//! A line that names a path under `files/home/@user@` is not read by `files_containing`,
//! because what is under `files/` is a path in this repository and these rules
//! are about paths on a machine. `include_str!` is the case that forced it: the
//! one crate that reads the compositor's file out of the tree has to spell the
//! whole name, a macro cannot be handed a directory someone asked for, and the
//! alternative was excusing a crate from a rule it keeps everywhere else.
//!
//! `tests/` is deliberately not read. What these rules are about is a program
//! that stays up for days on a handheld with no one watching it; a test is
//! bounded by the `cargo test` run that started it, and stands a fixture up on
//! purpose. A `mod tests` inside a `src` file is the same fixture in a
//! different place, so it is taken out here for the same reason -- and taking
//! it out is what lets a test say the whole path of the file it is about,
//! which is the most useful thing such a test can say.
//!
//! It is `#[cfg(test)]` followed by `mod tests {` that is taken out, and the
//! braces are counted to find the end of it. The attribute alone is not enough
//! to go on: it also stands over a `use` and over one variant of an enum, and
//! neither of those has a body to count.

#![expect(
  dead_code,
  reason = "every test binary compiles this whole module and each one asks it for a different half"
)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_operating_system_atomic_writes::{LocalFiles, Stored, filesystem};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use console_core_iteration::Step;
use console_core_never::Never;
pub use console_manifest_records::manifest::Section;
use console_manifest_records::manifest::{BuildName, LiveFile};
use console_repository::sources::{LocalSources, Spelled, Word, spells, under};

pub type Failure = Box<dyn std::error::Error>;

pub fn root() -> Result<PathBuf, Never> {
  let from = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));

  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(&from),
  ) {
    Ok(found) => Ok(found),
    Err(_not_reached_from_here) => Ok(from),
  }
}

pub fn beneath(root: &Path, relative: &str) -> Result<PathBuf, Failure> {
  let absolute = format!("/{relative}");
  let path = LiveFile::parse(&absolute)?;

  Ok(root.join(path))
}

pub fn read(at: &str) -> Result<String, Failure> {
  let Ok(root) = root();
  let path = beneath(&root, at)?;
  let held = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(path),
  )
  .map_err(|fault| format!("{at}: {fault}"))?;

  Ok(held)
}

pub fn missing(excused: &[&'static str]) -> Result<Vec<&'static str>, Never> {
  let Ok(root) = root();
  let crates = root.join("crates");
  let mut missing = Vec::new();

  for &named in excused {
    let name = match BuildName::parse(named) {
      Ok(name) => name,
      Err(_invalid_name) => {
        missing.push(named);
        continue;
      }
    };

    match LocalFiles::run(filesystem::metadata(crates.join(name))) {
      Ok(metadata) => missing.extend((!metadata.is_dir()).then_some(named)),
      Err(_missing_directory) => missing.push(named),
    }
  }

  Ok(missing)
}

pub fn crate_paths() -> Result<Vec<PathBuf>, Failure> {
  let Ok(root) = root();
  let entries = LocalFiles::run(filesystem::read_directory(root.join("crates")))?;
  let mut paths = Vec::new();

  for entry in entries {
    let item = entry?;
    let path = item.path();
    let metadata = LocalFiles::run(filesystem::metadata(&path))?;
    paths.extend(metadata.is_dir().then_some(path));
  }

  paths.sort();
  Ok(paths)
}

pub struct Cargo {
  pub package: Option<String>,
  pub bin: Option<Vec<Binary>>,
}

pub struct Binary {
  pub name: String,
  pub source: Option<PathBuf>,
}

impl Cargo {
  pub fn read(at: &Path, text: &str) -> Result<Self, Failure> {
    let table = text.parse::<toml::Table>()?;
    let package = table.get("package").map(Self::name).transpose()?;

    let bin = match table.get("bin") {
      None => None,
      Some(value) => {
        let targets = value
          .as_array()
          .ok_or("expected an array of binary targets")?;
        let mut binaries = Vec::new();

        for target in targets {
          let name = Self::name(target)?;
          let source = match target.get("path") {
            None => None,
            Some(path) => {
              let relative = path.as_str().ok_or("expected a binary source path")?;
              let source = beneath(at, relative)?;
              Some(source)
            }
          };

          binaries.push(Binary { name, source });
        }

        Some(binaries)
      }
    };

    Ok(Self { package, bin })
  }

  fn name(target: &toml::Value) -> Result<String, Failure> {
    let name = target
      .get("name")
      .and_then(toml::Value::as_str)
      .ok_or("expected a Cargo target name")?;
    let parsed = BuildName::parse(name)?;
    let Ok(valid) = parsed.as_str();
    Ok(valid.to_owned())
  }
}

pub fn cargo_manifests() -> Result<Vec<(PathBuf, Cargo)>, Failure> {
  let mut manifests = Vec::new();
  let paths = crate_paths()?;

  for at in paths {
    let path = at.join("Cargo.toml");

    match LocalFiles::run(console_operating_system_atomic_writes::read(&path)) {
      Ok(Stored::Text(held)) => {
        let cargo =
          Cargo::read(&at, &held).map_err(|fault| format!("{}: {fault}", path.display()))?;
        manifests.push((at, cargo));
      }
      Ok(Stored::Absent) => {}
      Ok(Stored::Failed(why)) => return Err(Failure::from(why)),
    }
  }

  Ok(manifests)
}

pub fn section(held: &str, section: Section) -> Result<Vec<String>, Failure> {
  use console_manifest_records::manifest::Manifest;

  let read = Manifest::read(held)?;
  let Ok(entries) = read.of(section);

  Ok(entries.to_vec())
}

pub const TREE: &str = "files/home/@user@";

pub fn names(held: &str, kind: Section) -> Result<BTreeSet<String>, Failure> {
  let entries = section(held, kind)?;
  Ok(entries.into_iter().collect())
}

pub fn files_containing(said: &str, excused: &[&str]) -> Result<Vec<String>, Failure> {
  Query::Path(said).files(excused)
}

pub fn naming(word: &str, excused: &[&str]) -> Result<Vec<String>, Failure> {
  Query::Word(word).files(excused)
}

enum Query<'a> {
  Path(&'a str),
  Word(&'a str),
}

impl Query<'_> {
  fn files(&self, excused: &[&str]) -> Result<Vec<String>, Failure> {
    let paths = sources(excused)?;
    let mut found = Vec::new();

    for at in paths {
      let text = LocalFiles::run(filesystem::read_text(&at))?;
      let Ok(code) = without_tests(&text);
      let Ok(kept) = without_comments(&code);
      let Ok(matched) = self.in_source(&kept);

      match matched {
        Spelled::Yes => found.push(at.display().to_string()),
        Spelled::No => {}
      }
    }

    Ok(found)
  }

  fn in_source(&self, text: &str) -> Result<Spelled, Never> {
    match self {
      Self::Word(word) => spells(text, Word(word)),
      Self::Path(path) => {
        let lines: Vec<&str> = text
          .lines()
          .flat_map(|line| match line.find(TREE) {
            Some(_) => None,
            None => Some(line),
          })
          .collect();

        Ok(match lines.join("\n").find(*path) {
          Some(_) => Spelled::Yes,
          None => Spelled::No,
        })
      }
    }
  }
}

fn sources(excused: &[&str]) -> Result<Vec<PathBuf>, Failure> {
  let exclusions: BTreeSet<&str> = excused.iter().copied().collect();
  let mut found = Vec::new();
  let paths = crate_paths()?;

  for at in paths {
    let named = at
      .file_name()
      .and_then(|name| name.to_str())
      .ok_or("a crate named in UTF-8")?;

    match exclusions.get(named) {
      Some(_) => continue,
      None => {}
    }

    let Ok(inside) = LocalSources::run(under(&at.join("src")));

    found.extend(inside);
  }

  found.sort();
  Ok(found)
}

const FIXTURES: &str = "#[cfg(test)]\nmod tests {";

fn without_tests(said: &str) -> Result<String, Never> {
  let kept = console_core_iteration::iterate((String::new(), said), |(mut kept, rest)| {
    Ok(
      match rest.find(FIXTURES).and_then(|at| rest.split_at_checked(at)) {
        Some((before, from)) => {
          kept.push_str(before);

          let Ok(after) = past_the_body(from);

          Step::Again((kept, after))
        }
        None => {
          kept.push_str(rest);

          Step::Halt(kept)
        }
      },
    )
  });

  Ok(match kept {
    Ok(kept_2) => kept_2,
    Err(_endless) => said.to_string(),
  })
}

fn past_the_body(said: &str) -> Result<&str, Never> {
  let past = console_core_iteration::iterate((said.chars(), 0_u32), |(mut letters, depth)| {
    let letter = match letters.next() {
      Some(letter) => letter,
      None => return Ok(Step::Halt("")),
    };

    let now = match letter {
      '{' => depth.within_limits_add(1),
      '}' => depth.within_limits_subtract(1),
      _ => depth,
    };

    Ok(match (letter, now) {
      ('}', 0) => Step::Halt(letters.as_str()),
      _ => Step::Again((letters, now)),
    })
  });

  Ok(match past {
    Ok(past_2) => past_2,
    Err(_endless) => "",
  })
}

fn without_comments(said: &str) -> Result<String, Never> {
  Ok(
    said
      .lines()
      .map(|line| line.split_once("//").map_or(line, |(kept, _)| kept))
      .collect::<Vec<&str>>()
      .join("\n"),
  )
}
