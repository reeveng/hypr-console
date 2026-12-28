//! What a program in `[build]` is called, and which crate it came out of.
//!
//! There are two kinds of name in that list and only one of them ever had a
//! rule. A binary is named for what someone types is true of `console` itself
//! and of the handful a person reaches for by hand, and false of `bar-clock`,
//! `home-square`, `panel-pictures` and `files-thumbnails`, which no one has ever
//! typed: they are reached for by a unit, by the bar's configuration, by a
//! keybinding or by another program of ours. With no rule covering them each
//! was named by whoever wrote it, which is the whole of why `[build]` reads
//! like twenty separate ideas.
//!
//! So: a **command** is typed and opens with `console-` -- or is `console`
//! itself, which is the one program named for the whole desktop rather than for
//! a part of it -- and a **part** is
//! reached for by something else and opens with a word its own crate's name
//! holds. A part then says which crate it came out of, and `[build]` sorted
//! is `ls crates/` sorted -- which is what makes the list readable rather than
//! a pile.
//!
//! The word rather than the whole name, because a crate's name is its job in
//! as few words as say it and a binary is one thing that crate does: `bar-clock`
//! out of `console-status-bar` and `home-square` out of `console-home-screen`
//! are each a part of what the crate is for, and demanding the whole subject
//! would name them `status-bar-clock` and `home-screen-square`. The family word
//! comes off first, because `console-input-keyboard` is in the `input` family
//! and its subject is the keyboard.
//!
//! What this cannot ask is whether the word a part opens with is the one worth
//! opening with. `bar-` names what consumes the output rather than what
//! produces it, and it reads as a family only because three crates happen to
//! agree; the test catches the two that do not agree and a reader has to catch
//! the rest. That is the same half a name test always leaves behind, and it is
//! the reason the crate rule is a walk rather than a lint.

use console_core_iteration::reject::*;

mod reading;

use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use reading::{Failure, Section, read, root, section};

enum TomlLine {
  Section,
  Other,
}

impl From<bool> for TomlLine {
  fn from(section: bool) -> Self {
    match section {
      true => Self::Section,
      false => Self::Other,
    }
  }
}

enum ProgramWords {
  WithFamily,
  WithoutFamily,
}

impl From<bool> for ProgramWords {
  fn from(with_family: bool) -> Self {
    match with_family {
      true => Self::WithFamily,
      false => Self::WithoutFamily,
    }
  }
}

const THE_ENGINE: &str = "console";

#[doc = "Installed notification panel command retained after it moved to the panel service."]
const NOTIFICATION_PANEL: (&str, &str) = ("notifications-panel", "console-panel-service");

const FAMILIES: [&str; 6] = [
  "application",
  "core",
  "input",
  "manifest",
  "program",
  "test",
];

fn built_by() -> Result<BTreeMap<String, String>, Failure> {
  let Ok(root) = root();
  let mut held = BTreeMap::new();

  let entries = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(root.join("crates")),
  )?;

  for entry in entries {
    let entry_2 = entry?;
    let at = entry_2.path();
    let named = match at.file_name().and_then(|named| named.to_str()) {
      Some(named) => named.to_string(),
      None => continue,
    };

    let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at.join("Cargo.toml")),
    ) {
      Ok(said) => said,
      Err(_nothing_there) => continue,
    };

    let mut inside = false;

    'lines: for line in said.lines().map(str::trim) {
      match TomlLine::from(line.starts_with('[')) {
        TomlLine::Section => {
          inside = line == "[[bin]]";
          continue 'lines;
        }
        TomlLine::Other => {}
      }

      let binary = match inside.then(|| line.strip_prefix("name")).flatten() {
        Some(rest) => rest.trim_start_matches([' ', '=']).trim_matches('"'),
        None => continue 'lines,
      };

      match binary {
        "" => {}
        name => {
          held.insert(name.to_string(), named.clone());
        }
      }
    }
  }

  Ok(held)
}

fn subject(crate_: &str) -> Result<BTreeSet<String>, Never> {
  let said = crate_.strip_prefix("console-").map_or(crate_, |rest| rest);
  let words: Vec<&str> = said.split('-').collect();

  let kept = match words.split_first() {
    Some((first, rest)) => {
      match ProgramWords::from(matches!((FAMILIES.contains(first), rest), (true, [_, ..]))) {
        ProgramWords::WithFamily => rest.to_vec(),
        ProgramWords::WithoutFamily => words,
      }
    }
    None => words,
  };

  Ok(kept.into_iter().map(str::to_string).collect())
}

#[test]
fn every_program_the_manifest_builds_is_one_a_crate_here_declares() -> Result<(), Failure> {
  let built = built_by()?;
  let held = read("desktop.conf")?;
  let named = section(&held, Section::Build)?;
  let strange: Vec<String> = named
    .into_iter()
    .reject(|named_2| built.contains_key(named_2))
    .collect();

  assert!(
    strange.is_empty(),
    "[build] names what no crate builds: {strange:?}",
  );

  Ok(())
}

#[test]
fn a_part_is_named_for_the_crate_it_came_out_of() -> Result<(), Failure> {
  let built = built_by()?;
  let held = read("desktop.conf")?;
  let named = section(&held, Section::Build)?;

  let strange: Vec<String> = named
    .into_iter()
    .reject(|named_2| named_2 == THE_ENGINE)
    .reject(|named_2| named_2.starts_with("console-"))
    .flat_map(|named_3| {
      built
        .get(&named_3)
        .map(|crate_| (named_3.clone(), crate_.clone()))
    })
    .reject(|(named_4, crate_)| {
      let opening = named_4
        .split_once('-')
        .map_or(named_4.as_str(), |(opening, _)| opening);
      let Ok(subject) = subject(crate_);

      subject.contains(opening)
    })
    .reject(|(binary, package)| (binary.as_str(), package.as_str()) == NOTIFICATION_PANEL)
    .map(|(named_5, crate_)| format!("{named}, out of {crate_}", named = named_5))
    .collect();

  assert!(
    strange.is_empty(),
    "a program in [build] is either a command, which is typed and opens with console-, \
         or a part, which is reached for by something else and opens with a word of the crate \
         it came out of -- these are neither: {strange:?}",
  );

  Ok(())
}
