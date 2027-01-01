//! What is true on one machine and not on the others.
//!
//! `desktop.conf` is this desktop, and for a year it was also this handheld:
//! the pad's own device definition, the rule that silences its motors, the
//! Steam session the left button crosses to. Every one of those lines is right
//! and every one of them is about a Lenovo Legion Go, so a machine that is not
//! one had no way to apply the manifest without being handed another machine's
//! hardware.
//!
//! The answer is not a file per machine. A desktop that cannot be installed
//! until someone writes a file for their laptop is a desktop with one
//! installation, and a manifest that grows a section per device is a manifest
//! no one can read. So this is the exceptions, most machines match nothing in
//! it, and what they get is `desktop.conf` and nothing else.
//!
//! A machine is named by what its firmware calls itself. `matches` is read
//! against `product_name` and `product_family` under `/sys/class/dmi/id`, case
//! folded, a part of the name being enough -- which is the question omarchy's
//! `omarchy-hw-match` asks for each of its own hardware fixes, and the same one
//! InputPlumber's device files ask in their `dmi_data` block. Two answers
//! already agree on where this fact lives, and the kernel's own panel
//! orientation quirks and systemd's hwdb are the same table a layer down.
//!
//! What is not here, and must not arrive: a condition, a default, a value
//! computed from another value. A block is selected or it is not, and what is
//! inside it is the manifest's own vocabulary, laid down after `desktop.conf`
//! in the same order by the same code. The moment this file can compute, the
//! machine stops being readable as a description of itself.
//!
//! Setup reads the same profiles from its build of `machines.conf`. A platform
//! restricts the checklist. Older recorded manifests omit it and still supply
//! their overlays for pruning. Ambiguous matches stop both readers.
//!
//! [`here`] is what this machine gets, which is one block or none. What any
//! machine gets is a different question and is asked on a laptop rather than on
//! a machine: `the_tree` crosses every file under `files/` against the manifest,
//! and a path carried for the handheld is carried, so that test reads both files
//! and this one does not have to answer for it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use console_core_initialization_files::{borrowed_assignment, heading, without_a_comment};
use console_core_never::Never;
use console_core_schema::{Codec, Effect, Identity, Schema};
use console_core_words::Words;
use console_operating_system_atomic_writes::{LocalFiles, Stored};

use crate::manifest::Section;
use crate::unapplied::Unapplied;

pub const AT: &str = "machines.conf";
pub const SHIPPED: &str = include_str!("../../../machines.conf");

pub const MATCHES: &str = "matches";

pub const FIRMWARE: &str = "/sys/devices/virtual/dmi/id";

const JOINED: char = '.';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named<'a>(pub &'a str);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
#[schema(name)]
pub enum Platform {
  #[words(name = "desktop")]
  Desktop,
  #[words(name = "handheld")]
  Handheld,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
  pub named: String,
  pub matches: String,
  pub platform: Option<Platform>,
  overlay: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fits {
  ThisMachine,
  Another,
}

fn invalid(fault: String) -> Unapplied {
  Unapplied::Unsaid(Path::new(AT).to_owned(), fault)
}

pub struct Profiles;

impl Schema for Profiles {
  type Value = Vec<Machine>;
  type Encoded = str;
  type Requirements = ();
  type Error = Unapplied;
  type Description = &'static [Platform];

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok(Platform::VARIANTS)
  }

  fn check(&self, rows: &Self::Value) -> Result<(), Unapplied> {
    let mut names = BTreeSet::new();
    let mut patterns = BTreeSet::new();
    for row in rows {
      let name = row.named.as_str();
      match (
        name,
        name.trim() == name,
        name.contains(['[', ']', '.', '#', '\r', '\n']),
        names.insert(name),
      ) {
        ("", _, _, _) | (_, false, _, _) | (_, _, true, _) | (_, _, _, false) => {
          return Err(invalid(format!("Invalid or repeated profile [{name}]")));
        }
        (_, true, false, true) => {}
      }
      let pattern = row.matches.as_str();
      match (pattern.trim(), pattern.contains(['#', '\r', '\n'])) {
        ("", _) => return Err(Unapplied::NoMatches(name.to_owned())),
        (trimmed, false) if trimmed == pattern && patterns.insert(pattern.to_lowercase()) => {}
        _ => {
          return Err(invalid(format!(
            "Invalid or repeated matches value in [{name}]"
          )));
        }
      }
    }
    Ok(())
  }

  fn read(&self, said: &str, _: &mut ()) -> Result<Self::Value, Unapplied> {
    let Ok(groups) = groups(said);
    let mut rows = Vec::new();
    let mut overlays = BTreeMap::new();
    for group in groups {
      let name = group
        .name
        .ok_or_else(|| Unapplied::BeforeAnySection(AT.to_owned(), group.lines.join("\n")))?;
      match name.split_once(JOINED) {
        Some((owner, section)) => {
          let Ok(kind) = Section::from_name(section);
          kind.ok_or_else(|| Unapplied::NoSuchSection(AT.to_owned(), name.to_owned()))?;
          let Ok(()) = group.append(&mut overlays, owner, section);
        }
        None => {
          let mut row = Machine {
            named: name.to_owned(),
            matches: String::new(),
            platform: None,
            overlay: Vec::new(),
          };
          for field in group.lines {
            row.assign(field)?;
          }
          rows.push(row);
        }
      }
    }
    for row in &mut rows {
      if let Some(overlay) = overlays.remove(&row.named) {
        row.overlay = overlay;
      }
    }
    match overlays.first_key_value() {
      Some((owner, _)) => Err(invalid(format!("Missing profile [{owner}]"))),
      None => Ok(rows),
    }
  }

  fn write(&self, rows: &Self::Value, _: &mut ()) -> Result<String, Unapplied> {
    let mut out = String::new();
    for row in rows {
      out.push_str(&format!("[{}]\n{MATCHES} = {}\n", row.named, row.matches));
      if let Some(platform) = row.platform {
        let Ok(name) = platform.name();
        out.push_str(&format!("platform = {name}\n"));
      }
      let Ok(overlay) = render(&row.overlay, &format!("{}.", row.named));
      out.push_str(&overlay);
    }
    Ok(out)
  }
}

pub fn every(said: &str) -> Result<Vec<Machine>, Unapplied> {
  Profiles.decode(said)
}

pub fn called(firmware: &Path) -> Result<Vec<String>, Never> {
  let mut every: Vec<String> = Vec::new();

  for attribute in [
    firmware.join("product_name"),
    firmware.join("product_family"),
  ] {
    let Ok(stored) = LocalFiles::run(console_operating_system_atomic_writes::read(&attribute));
    let said = match stored {
      Stored::Text(text) => text,
      Stored::Absent | Stored::Failed(_) => continue,
    };

    let said_2 = said.trim().to_owned();

    match said_2.len() {
      0 => {}
      1.. => every.push(said_2),
    }
  }

  Ok(every)
}

impl Machine {
  fn assign(&mut self, line: &str) -> Result<(), Unapplied> {
    let Ok(field) = borrowed_assignment(line);
    match field {
      Some((MATCHES, "")) => return Err(Unapplied::NoMatches(self.named.clone())),
      Some((MATCHES, pattern)) if self.matches.is_empty() => self.matches = pattern.to_owned(),
      Some(("platform", value)) if self.platform.is_none() => {
        let platform = Platform::SCHEMA
          .decode(value)
          .map_err(|_| invalid(format!("Unknown platform in [{}]", self.named)))?;
        self.platform = Some(platform);
      }
      _ => {
        return Err(invalid(format!(
          "Invalid or repeated field in [{}]: {line}",
          self.named
        )));
      }
    }
    Ok(())
  }

  pub fn fits(&self, called: &[String]) -> Result<Fits, Never> {
    let wanted = self.matches.trim().to_lowercase();

    Ok(
      match called
        .iter()
        .find_map(|name| name.to_lowercase().find(&wanted))
      {
        Some(_) => Fits::ThisMachine,
        None => Fits::Another,
      },
    )
  }
}

struct Group<'a> {
  name: Option<&'a str>,
  lines: Vec<&'a str>,
}

impl Group<'_> {
  fn append(
    self,
    overlays: &mut BTreeMap<String, Vec<(String, String)>>,
    owner: &str,
    section: &str,
  ) -> Result<(), Never> {
    let held = overlays.entry(owner.to_owned()).or_default();
    held.extend(
      self
        .lines
        .into_iter()
        .map(|line| (section.to_owned(), line.to_owned())),
    );
    Ok(())
  }
}

fn groups(said: &str) -> Result<Vec<Group<'_>>, Never> {
  let mut groups = Vec::new();
  for raw in said.lines() {
    let Ok(line) = without_a_comment(raw);
    let Ok(name) = heading(line);
    match (name, line, groups.last_mut()) {
      (Some(_), _, _) => groups.push(Group {
        name,
        lines: Vec::new(),
      }),
      (None, "", _) => {}
      (None, _, Some(group)) => group.lines.push(line),
      (None, _, None) => groups.push(Group {
        name,
        lines: vec![line],
      }),
    }
  }
  Ok(groups)
}

// Repository audits also read historical overlays without selecting a machine.
pub fn entries(said: &str) -> Result<BTreeMap<String, Vec<(String, String)>>, Never> {
  let Ok(groups) = groups(said);
  let mut overlays = BTreeMap::new();
  for group in groups {
    if let Some((owner, section)) = group.name.and_then(|name| name.split_once(JOINED)) {
      let Ok(()) = group.append(&mut overlays, owner, section);
    }
  }
  Ok(overlays)
}

pub fn said_as_manifest(held: &[(String, String)]) -> Result<String, Never> {
  render(held, "")
}

fn render(held: &[(String, String)], prefix: &str) -> Result<String, Never> {
  let mut out = String::new();
  let mut under: Option<&str> = None;

  for (section, entry) in held {
    match under.cmp(&Some(section.as_str())) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        out.push_str(&format!("[{prefix}{section}]\n"));

        under = Some(section);
      }
    }

    out.push_str(&format!("{entry}\n"));
  }

  Ok(out)
}

pub fn of_every(said: &str) -> Result<String, Never> {
  let Ok(entries) = entries(said);

  Ok(
    entries
      .values()
      .map(|held| {
        let Ok(said_2) = said_as_manifest(held);

        said_2
      })
      .collect(),
  )
}

pub fn of(said: &str, machine: Named<'_>) -> Result<String, Never> {
  let Named(named) = machine;
  let Ok(entries) = entries(said);

  match entries.get(named) {
    Some(held) => said_as_manifest(held),
    None => Ok(String::new()),
  }
}

pub fn here(said: &str, firmware: &Path) -> Result<String, Unapplied> {
  let rows = every(said)?;
  let Ok(called) = called(firmware);
  let selected = identify(&rows, &called)?;
  match selected {
    Some(machine) => {
      let Ok(held) = said_as_manifest(&machine.overlay);
      Ok(held)
    }
    None => Ok(String::new()),
  }
}

pub fn identify<'a>(
  rows: &'a [Machine],
  called: &[String],
) -> Result<Option<&'a Machine>, Unapplied> {
  let fits = |row: &Machine| {
    let Ok(found) = row.fits(called);
    found
  };
  let lookup = Identity::<Fits>::SCHEMA;
  let Ok(first) = lookup
    .first_by_key(rows, &Fits::ThisMachine, fits)
    .run(&mut ());
  let Some(candidate) = first else {
    return Ok(None);
  };
  let Ok(unique) = lookup
    .unique_by_key(rows, &Fits::ThisMachine, fits)
    .run(&mut ());
  match unique {
    Some(row) => Ok(Some(row)),
    None => Err(invalid(format!(
      "Multiple profiles match this machine, including [{}]",
      candidate.named
    ))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_operating_system_atomic_writes::filesystem::TemporaryPath;

  const TABLE: &str = "\
[legion-go]
matches = Legion Go

[legion-go.files]
/usr/share/inputplumber/devices/50-legion_go.yaml
/etc/udev/rules.d/92-console-haptics.rules

[legion-go.masked]
cachyos-gamescope-autologin.service

[a-tablet]
matches = Surface Pro

[a-tablet.packages]
iptsd
";

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn shipped_and_recorded_profiles_round_trip_with_their_overlays() -> Result<(), Failure> {
    for source in [
      SHIPPED,
      TABLE,
      "[pc]\nmatches = a=b\nplatform = desktop\n[pc.files]\n/etc/a once\n",
    ] {
      let rows = Profiles.decode(source)?;
      let encoded = Profiles.encode(&rows)?;
      let decoded = Profiles.decode(&encoded)?;
      assert_eq!(decoded, rows);
      assert_eq!(of_every(source), of_every(&encoded));
    }
    let rows = Profiles.decode(SHIPPED)?;
    for row in rows {
      assert!(row.platform.is_some(), "missing platform for {}", row.named);
    }
    Ok(())
  }

  #[test]
  fn malformed_or_duplicated_profile_fields_are_rejected() {
    for source in [
      "matches = stray",
      "[]\nmatches = empty",
      "[a]\nmatches = # empty",
      "[a]\nmatches = x\nmatches = y",
      "[a]\nmatches = x\nplatform = handheld\nplatform = desktop",
      "[a]\nmatches = x\nplatform = unknown",
      "[a]\nmatches = x\ncommand = run",
      "[a]\nmatches = x\n[a]\nmatches = y",
      "[a]\nmatches = x\n[b]\nmatches = X",
      "[a]\nmatches = x\n[a.unknown]\nentry",
      "[orphan.files]\n/etc/a",
    ] {
      assert!(Profiles.decode(source).is_err(), "{source}");
    }
  }

  #[test]
  fn overlapping_profiles_never_merge_even_across_dmi_fields() -> Result<(), Failure> {
    let at = firmware(
      "ambiguous",
      &[("product_name", "Pad 7"), ("product_family", "Tablet")],
    )?;
    for pattern in ["Pad", "Tablet"] {
      let first = "[one]\nmatches = Pad 7\n[one.files]\n/etc/a\n";
      let second = format!("[two]\nmatches = {pattern}\n[two.files]\n/etc/b\n");
      for table in [format!("{first}{second}"), format!("{second}{first}")] {
        assert!(matches!(here(&table, &at), Err(Unapplied::Unsaid(_, _))));
      }
    }
    Ok(())
  }

  #[test]
  fn matching_both_attributes_selects_one_overlay_once() -> Result<(), Failure> {
    let at = firmware(
      "same",
      &[("product_name", "Pad 7"), ("product_family", "PAD")],
    )?;
    let table =
      "[pad] # profile\nmatches = pad # literal\nplatform = handheld\n[pad.files]\n/etc/a\n";
    let overlay = here(table, &at)?;
    assert_eq!(overlay, "[files]\n/etc/a\n");
    Ok(())
  }

  fn firmware(whose: &str, said: &[(&str, &str)]) -> Result<TemporaryPath, Failure> {
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private(&format!("machines-{whose}")),
    )?;
    let Ok(at) = TemporaryPath::directory(path, |path, fault| {
      eprintln!(
        "Failed to clean up firmware fixture {}: {fault}",
        path.display()
      )
    });

    for (named, holds) in said {
      let name = crate::manifest::BuildName::parse(named)?;
      LocalFiles::run(console_operating_system_atomic_writes::whole(
        &at.join(name),
        format!("{holds}\n").as_bytes(),
      ))?;
    }

    Ok(at)
  }

  #[test]
  fn a_machine_is_what_its_firmware_calls_it() -> Result<(), Failure> {
    let at = firmware(
      "handheld",
      &[("product_name", "83E1"), ("product_family", "Legion Go")],
    )?;
    let said = here(TABLE, &at)?;

    assert_eq!(
      said,
      "[files]\n/usr/share/inputplumber/devices/50-legion_go.yaml\n\
             /etc/udev/rules.d/92-console-haptics.rules\n\
             [masked]\ncachyos-gamescope-autologin.service\n"
    );

    Ok(())
  }

  #[test]
  fn a_machine_in_no_block_gets_nothing_rather_than_someone_elses_hardware() -> Result<(), Failure>
  {
    let at = firmware(
      "laptop",
      &[
        ("product_name", "21MC001RCK"),
        ("product_family", "ThinkPad T14 Gen 5"),
      ],
    )?;
    let said = here(TABLE, &at)?;

    assert_eq!(said, "", "a laptop needs no file in this repository");

    Ok(())
  }

  #[test]
  fn a_part_of_the_name_is_enough_and_case_is_not_a_question() -> Result<(), Failure> {
    let at = firmware("tablet", &[("product_name", "Surface Pro 9 for Business")])?;
    let said = here(TABLE, &at)?;

    assert_eq!(said, "[packages]\niptsd\n");

    Ok(())
  }

  #[test]
  fn firmware_that_says_nothing_at_all_is_a_machine_with_no_block() -> Result<(), Failure> {
    let at = firmware("nothing", &[])?;
    let said = here(TABLE, &at)?;

    assert_eq!(said, "");

    Ok(())
  }

  #[test]
  fn a_machine_that_nothing_can_ever_be_is_a_fault_in_the_file() -> Result<(), Failure> {
    let said = "[legion-go]\n\n[legion-go.files]\n/etc/a\n";

    let refused = here(said, Path::new("/nowhere"));

    assert!(
      matches!(refused, Err(Unapplied::NoMatches(..))),
      "a block with no matches line selects nothing and says nothing: {refused:?}"
    );

    Ok(())
  }

  #[test]
  fn the_blocks_are_read_in_the_manifests_own_vocabulary() -> Result<(), Failure> {
    let at = firmware("vocabulary", &[("product_name", "Legion Go")])?;
    let said = here(TABLE, &at)?;
    let read = crate::manifest::Manifest::read(&said)?;
    let Ok(files) = read.of(crate::manifest::Section::Files);

    assert_eq!(files.len(), 2);

    let Ok(masked) = read.of(crate::manifest::Section::Masked);

    assert_eq!(masked, ["cachyos-gamescope-autologin.service"]);

    Ok(())
  }
}
