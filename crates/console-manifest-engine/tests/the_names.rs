//! A desktop entry is named for something this tree still uses.
//!
//! The filename of a `.desktop` file is not decoration and it is not the name
//! anyone reads: `Name=` inside it is what a person sees. The filename is the
//! identity every other file points at. `mimeapps.list` names one to say what
//! opens a song, and the menu reads the directory. So it is a name, in the
//! sense every other name here is, and it goes stale the same way -- silently,
//! and only on the machines that already applied it, because an apply installs
//! a name and has never removed one.
//!
//! Two had gone stale before anything looked. `console-music.desktop` named a
//! crate that had been renamed, and `console-dictate.desktop` named nothing on
//! the machine at all -- the crate was `console-input-dictation`, the binary
//! was `dictate`, and that filename was the only place the third name existed.
//! Neither was a fault anyone could see, and that is the argument for reading
//! it here rather than noticing it.
//!
//! Both of those names have since come round: the crate is `console-music`
//! again and the binary a person runs is `console-dictate`, so the two entries
//! this test was written about are the two it now passes. That is the shape of
//! the thing rather than a coincidence. A filename is right for as long as
//! something crosses it against what the tree says today, and a rename that
//! moves the other half is exactly how it stops being.
//!
//! An entry can retain its filename when a crate or binary is renamed. The
//! entry's main executable must then resolve to a program the manifest builds
//! or installs. The machine overlays also carry their own entries and programs.
//!
//! The mime list is read for this desktop's own entries only. It also names
//! `librewolf.desktop`, which a package installs and this tree has no copy of,
//! and asking whether that file exists would be asking the machine a question
//! the manifest cannot answer.

mod reading;

use std::collections::BTreeSet;
use std::path::Path;

use console_manifest_records::machines;
use reading::{Failure, Section, read, root, section};

fn crates() -> Result<BTreeSet<String>, Failure> {
  let paths = reading::crate_paths()?;
  Ok(
    paths
      .iter()
      .flat_map(|path| {
        path
          .file_name()
          .and_then(|name| name.to_str())
          .map(str::to_owned)
      })
      .collect(),
  )
}

fn entries() -> Result<Vec<String>, Failure> {
  let Ok(root) = root();
  let mut found = Vec::new();

  let entries = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(
      root.join("files/usr/share/applications"),
    ),
  )?;

  for entry in entries {
    let entry_2 = entry?;
    let path = entry_2.path();
    let extension = path.extension().and_then(|kind| kind.to_str());

    match extension {
      Some("desktop") => found.extend(
        path
          .file_stem()
          .and_then(|stem| stem.to_str())
          .map(str::to_owned),
      ),
      Some(_) | None => {}
    }
  }

  found.sort();

  Ok(found)
}

fn known() -> Result<BTreeSet<String>, Failure> {
  let held = read("desktop.conf")?;
  let mut names = crates()?;
  let build = installed(Section::Build)?;
  let packages = section(&held, Section::Packages)?;

  names.extend(build);
  names.extend(packages.iter().map(|name| format!("console-{name}")));
  names.extend(packages);

  Ok(names)
}

fn installed(kind: Section) -> Result<BTreeSet<String>, Failure> {
  let desktop = read("desktop.conf")?;
  installed_with_desktop(kind, &desktop)
}

fn installed_with_desktop(kind: Section, desktop: &str) -> Result<BTreeSet<String>, Failure> {
  let overlays = read("machines.conf")?;
  let listed = section(desktop, kind)?;
  let mut installed: BTreeSet<String> = listed.into_iter().collect();
  let machines = machines::every(&overlays)?;

  for machine in machines {
    let Ok(manifest) = machines::of(&overlays, machines::Named(&machine.named));
    let entries = section(&manifest, kind)?;
    installed.extend(entries);
  }

  Ok(installed)
}

fn executable(entry: &str) -> Result<Option<String>, Failure> {
  let desktop = read(&format!("files/usr/share/applications/{entry}.desktop"))?;
  let program = desktop
    .lines()
    .find_map(|line| line.strip_prefix("Exec="))
    .and_then(|command| command.split_whitespace().next())
    .and_then(|command| Path::new(command).file_name())
    .and_then(|name| name.to_str());

  Ok(program.map(str::to_owned))
}

#[test]
fn every_desktop_entry_is_named_for_something_this_tree_still_uses() -> Result<(), Failure> {
  let known = known()?;
  let stale = prepare_stale(&known)?;

  assert!(
    stale.is_empty(),
    "these entries have neither a known desktop ID nor a known executable: {stale:?}",
  );

  Ok(())
}

#[cfg(test)]
fn prepare_stale(known: &BTreeSet<String>) -> Result<Vec<String>, Failure> {
  let entries = entries()?;
  let mut stale = Vec::new();

  for name in entries {
    match known.get(&name) {
      Some(_) => continue,
      None => {}
    }

    let program = executable(&name)?;

    match program.as_ref().and_then(|command| known.get(command)) {
      Some(_) => {}
      None => stale.push(name),
    }
  }

  Ok(stale)
}

#[test]
fn every_entry_the_mime_list_points_at_is_one_this_tree_installs() -> Result<(), Failure> {
  let list = read("files/etc/xdg/mimeapps.list")?;
  let entries = entries()?;
  let held: BTreeSet<String> = entries.into_iter().collect();

  let missing: Vec<&str> = list
    .lines()
    .flat_map(|line| line.split_once('='))
    .flat_map(|(_kind, said)| said.split(';').map(str::trim))
    .flat_map(|entry| {
      let part = entry.strip_prefix("console-")?;
      let _ = part.strip_suffix(".desktop")?;

      match held.get(entry.trim_end_matches(".desktop")) {
        Some(_) => None,
        None => Some(entry),
      }
    })
    .collect();

  assert!(
    missing.is_empty(),
    "mimeapps.list points at entries this tree does not install: {missing:?}",
  );

  Ok(())
}

#[test]
fn the_manifest_installs_every_entry_that_is_in_the_tree() -> Result<(), Failure> {
  let installed = installed(Section::Files)?;

  let entries = entries()?;
  let unnamed: Vec<String> = entries
    .into_iter()
    .flat_map(
      |name| match installed.get(&format!("/usr/share/applications/{name}.desktop")) {
        Some(_) => None,
        None => Some(name),
      },
    )
    .collect();

  assert!(
    unnamed.is_empty(),
    "in the tree and not in [files]: {unnamed:?}"
  );

  Ok(())
}
