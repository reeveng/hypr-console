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

mod reading;

use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use reading::{Failure, Section, cargo_manifests, names, read, section};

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
  let mut held = BTreeMap::new();
  let crates = cargo_manifests()?;

  for (at, cargo) in crates {
    let named = at
      .file_name()
      .and_then(|name| name.to_str())
      .ok_or("a UTF-8 crate name")?;

    for binary in cargo.bin.into_iter().flatten() {
      let _ = held.insert(binary.name, named.to_owned());
    }
  }

  Ok(held)
}

fn subject(crate_: &str) -> Result<BTreeSet<&str>, Never> {
  let said = crate_.strip_prefix("console-").map_or(crate_, |rest| rest);
  let words: Vec<&str> = said.split('-').collect();

  let subject = match words.as_slice() {
    [] | [_] => words.as_slice(),
    [first, rest @ ..] => match FAMILIES.contains(first) {
      true => rest,
      false => words.as_slice(),
    },
  };

  Ok(subject.iter().copied().collect())
}

fn misnamed((binary, package): (&str, &str)) -> Result<Option<String>, Never> {
  match (binary, package) {
    (THE_ENGINE, _) | NOTIFICATION_PANEL => return Ok(None),
    _ => {}
  }

  match binary.strip_prefix("console-") {
    Some(_) => return Ok(None),
    None => {}
  }

  let opening = binary
    .split_once('-')
    .map_or(binary, |(opening, _)| opening);
  let Ok(words) = subject(package);

  Ok(match words.get(opening) {
    Some(_) => None,
    None => Some(format!("{binary}, out of {package}")),
  })
}

#[test]
fn cargo_targets_follow_their_own_tables_and_must_stay_inside_the_crate() -> Result<(), Failure> {
  let directory = std::path::Path::new("example");
  let text = r#"
[package]
name = "console-example"
[[bin]]
name = "example-ui" # an explicit entry
path = "src/main.rs"
[[bin]]
name = "example-worker"
[package.metadata.console]
name = "unrelated"
"#;
  let cargo = reading::Cargo::read(directory, text)?;
  let binaries = cargo.bin.ok_or("missing binary targets")?;
  let targets: Vec<_> = binaries
    .into_iter()
    .map(|binary| (binary.name, binary.source))
    .collect();
  assert_eq!(
    targets,
    [
      (
        String::from("example-ui"),
        Some(directory.join("src/main.rs"))
      ),
      (String::from("example-worker"), None),
    ]
  );

  for invalid in [
    "[[bin]]\nname = 'bad/name'",
    "[[bin]]\nname = 'bad'\npath = '../other/src/main.rs'",
    "[[bin]]\nname = 'bad'\npath = '/other/src/main.rs'",
  ] {
    match reading::Cargo::read(directory, invalid) {
      Ok(_) => {
        return Err(Failure::from(format!(
          "accepted an invalid target {invalid}"
        )));
      }
      Err(fault) => assert!(
        fault.is::<console_manifest_engine::unapplied::Unapplied>(),
        "expected the manifest to reject {invalid}, got {fault}"
      ),
    }
  }

  Ok(())
}

#[test]
fn every_program_the_manifest_builds_is_one_a_crate_here_declares() -> Result<(), Failure> {
  let built = built_by()?;
  let held = read("desktop.conf")?;
  let named = names(&held, Section::Build)?;
  let programs = built.into_keys().collect();
  let strange: Vec<_> = named.difference(&programs).collect();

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
    .iter()
    .flat_map(|binary| {
      let package = built.get(binary)?;
      let Ok(problem) = misnamed((binary, package));
      problem
    })
    .collect();

  assert!(
    strange.is_empty(),
    "a program in [build] is either a command, which is typed and opens with console-, \
         or a part, which is reached for by something else and opens with a word of the crate \
         it came out of -- these are neither: {strange:?}",
  );

  Ok(())
}
