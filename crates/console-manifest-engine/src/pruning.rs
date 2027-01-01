//! Taking back what an older manifest put on this machine and this one does not name.
//!
//! The manifest says what must be here and has never said what must not, so a
//! name that left it stayed on every machine that applied it, and the answer
//! was a sweep written by hand as a migration and a gate that refused a
//! removal without one. Nix and Kubernetes' prune answer it from the other end:
//! they compare against what was last applied and take the difference
//! themselves. This machine has had what that needs since `generations` began
//! -- every apply is recorded with the commit it came from, and the tree on the
//! machine is a clone holding that commit -- so what the engine placed here is
//! a question git answers, and what it placed that the manifest has stopped
//! naming is that answer less today's.
//!
//! What is taken is only what the records say this engine put here, and only
//! as it put it there. A file is taken when it still holds what one of those
//! commits shipped; one that holds anything else was edited since, or written
//! by whatever it was handed to, and is reported and left, as a `once` file is
//! and as a file a package now owns is. A program in `[build]` was compiled
//! here and no commit holds what it was, so the only question asked of one is
//! whether a package owns it. A unit is disabled and stopped, or unmasked, and
//! its file, when `[files]` named it, goes with the rest.
//!
//! Nothing is deleted. What is taken goes to an attic under `/var/tmp`, as every
//! hand-written sweep has done since the rename, because a removal nobody can
//! check afterwards is one nobody can say happened the way it claimed.
//!
//! A name a migration claims, or that `left-on-purpose` answers for, is not
//! taken here: somebody said what to do with it, and a migration that carried
//! a setting forward before moving the file is exactly the judgement this
//! arithmetic cannot make. The `migrations.md` note in Orbit is the rest,
//! including what is still written by hand.

use crate::up_to_date::UpToDate;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_words::Words;
use console_manifest_migrations::history::EVERY;
use console_manifest_migrations::{holds, sweeping, whoevers};
use console_package_manager::system::{LocalPacman, Ownership, owner};

use crate::generations;
use crate::install::{self, User};
use crate::machine;
use crate::machines;
use crate::manifest::{Configuration, Manifest, Reading, Section, Written};
use crate::unapplied::Unapplied;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
  Program(String),
  File { declared: String, written: Written },
  Enabled(String),
  Masked(String),
}

impl Left {
  pub fn about(&self) -> Result<&str, Never> {
    Ok(match self {
      Left::Program(live) => live,
      Left::File { declared, .. } => declared,
      Left::Enabled(unit) | Left::Masked(unit) => unit,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Standing {
  #[words(name = "left")]
  Left,
  #[words(name = "gone")]
  Gone,
  #[words(name = "edited, kept")]
  Edited,
  #[words(name = "written once, kept")]
  WrittenOnce,
  #[words(name = "a package's, kept")]
  Packaged,
  #[words(name = "cannot read, kept")]
  Invalid,
  #[words(name = "owner unknown, kept")]
  OwnerUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known<'a> {
  Versions(&'a [Vec<u8>]),
  Compiled,
}

#[derive(Debug, Clone)]
pub struct Recorded {
  pub commit: String,
  pub manifest: Manifest,
}

pub fn leftovers(
  recorded: &[Recorded],
  now: &Manifest,
  answered: &BTreeSet<String>,
) -> Result<Vec<Left>, Never> {
  let Ok(held_now) = current_entries(now);
  let mut ever: BTreeMap<String, Left> = BTreeMap::new();

  for one in recorded {
    let Ok(held) = current_entries(&one.manifest);

    for (holds, placed) in held {
      match placed {
        Left::File {
          written: Written::Once,
          ..
        } => {
          ever.insert(holds, placed);
        }
        Left::File {
          written: Written::Always,
          ..
        }
        | Left::Program(_)
        | Left::Enabled(_)
        | Left::Masked(_) => {
          ever.entry(holds).or_insert(placed);
        }
      }
    }
  }

  Ok(
    ever
      .into_iter()
      .flat_map(
        |(holds, placed)| match (held_now.get(&holds), answered.get(&holds)) {
          (None, None) => Some(placed),
          (Some(_), _) | (_, Some(_)) => None,
        },
      )
      .collect(),
  )
}

fn current_entries(manifest: &Manifest) -> Result<BTreeMap<String, Left>, Never> {
  let mut found = BTreeMap::new();

  for section in [
    Section::Build,
    Section::Files,
    Section::Services,
    Section::Masked,
  ] {
    let Ok(entries) = manifest.of(section);

    'over_entries: for entry in entries {
      let Ok(holds) = holds(section, entry);

      let holds_3 = match holds {
        Some(holds_2) => holds_2,
        None => continue 'over_entries,
      };

      let placed = match section {
        Section::Build => Left::Program(holds_3.clone()),
        Section::Files => {
          let Ok(written) = manifest.write_policy(entry);

          Left::File {
            declared: holds_3.clone(),
            written,
          }
        }
        Section::Services => Left::Enabled(entry.clone()),
        Section::Masked => Left::Masked(entry.clone()),
        Section::Packages | Section::Elsewhere => continue 'over_entries,
      };

      found.insert(holds_3, placed);
    }
  }

  Ok(found)
}

pub fn status(
  on: &Path,
  known: Known<'_>,
  written: Written,
  owned: Ownership,
  user: User<'_>,
) -> Result<Standing, Never> {
  let Ok(there) = entry_status(on);

  match there {
    Standing::Left => {}
    Standing::Gone
    | Standing::Edited
    | Standing::WrittenOnce
    | Standing::Packaged
    | Standing::Invalid
    | Standing::OwnerUnknown => {
      return Ok(there);
    }
  }

  match (owned, written) {
    (Ownership::Owned, _) => return Ok(Standing::Packaged),
    (Ownership::Unknown, _) => return Ok(Standing::OwnerUnknown),
    (Ownership::Unowned, Written::Once) => return Ok(Standing::WrittenOnce),
    (Ownership::Unowned, Written::Always) => {}
  }

  status_versions(on, known, user)
}

fn status_versions(on: &Path, known: Known<'_>, user: User<'_>) -> Result<Standing, Never> {
  let versions = match known {
    Known::Compiled => return Ok(Standing::Left),
    Known::Versions(versions) => versions,
  };

  status_with_versions(on, user, versions)
}

fn status_with_versions(
  on: &Path,
  user: User<'_>,
  versions: &[Vec<u8>],
) -> Result<Standing, Never> {
  let held = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(on),
  ) {
    Ok(held) => held,
    Err(_unreadable) => return Ok(Standing::Invalid),
  };

  for version in versions.iter() {
    let Ok(content) = install::content_on_machine(version, user);

    match UpToDate::contents(&content, &held) {
      Ok(UpToDate::Yes) => return Ok(Standing::Left),
      Ok(UpToDate::No) => {}
    }
  }

  Ok(Standing::Edited)
}

fn entry_status(on: &Path) -> Result<Standing, Never> {
  let there = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(on),
  ) {
    Ok(_there) => Standing::Left,
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Standing::Gone,
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Standing::Invalid,
    },
  };

  Ok(there)
}

pub(crate) struct AtticEntry<'a>(&'a Path);

impl<'a> AtticEntry<'a> {
  pub(crate) fn from_live(on: &'a Path) -> Result<Self, Unapplied> {
    let relative = match on.strip_prefix("/") {
      Ok(inside) => inside,
      Err(_relative) => on,
    };

    let invalid = || {
      Unapplied::Pruning(
        on.to_path_buf(),
        "the path must name a file beneath the attic".to_string(),
      )
    };
    let _name = relative.file_name().ok_or_else(invalid)?;

    for part in relative.components() {
      match part {
        Component::Normal(_) => {}
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
          return Err(invalid());
        }
      }
    }

    (!relative.as_os_str().as_encoded_bytes().contains(&0))
      .then_some(Self(relative))
      .ok_or_else(invalid)
  }
}

impl AsRef<Path> for AtticEntry<'_> {
  fn as_ref(&self) -> &Path {
    self.0
  }
}

pub fn take(on: &Path, attic: &Path) -> Result<PathBuf, Unapplied> {
  let inside = AtticEntry::from_live(on)?;
  let under = attic.join(inside);

  match under.parent() {
    Some(holding) => console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(holding),
    )
    .map_err(|fault| Unapplied::Making(holding.to_path_buf(), fault))?,
    None => {}
  }

  let Ok(mut moving) = Program::Mv.command();
  let moved = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    moving
      .args(["--no-target-directory", "--"])
      .arg(on)
      .arg(&under),
  )
  .map_err(|fault| Unapplied::Pruning(on.to_path_buf(), fault.to_string()))?;

  take_moved(on, under, &moved)
}

fn take_moved(
  on: &Path,
  under: PathBuf,
  moved: &std::process::Output,
) -> Result<PathBuf, Unapplied> {
  match moved.status.code() {
    Some(0) => Ok(under),
    Some(_) | None => {
      let said = match std::str::from_utf8(&moved.stderr) {
        Ok(diagnostic) => diagnostic.trim().to_owned(),
        Err(fault) => format!("mv returned a diagnostic in invalid UTF-8: {fault}"),
      };

      Err(Unapplied::Pruning(on.to_path_buf(), said))
    }
  }
}

pub struct Pending {
  pub left: Vec<(Left, Standing)>,
  pub unread: Vec<Unread>,
}

pub fn pending(root: &Path, now: &Manifest, user: User<'_>) -> Result<Pending, Unapplied> {
  let (recorded, unread) = recorded(root)?;
  let answered = pending_answered(root)?;

  let Ok(left) = leftovers(&recorded, now, &answered);
  let mut standing_of = Vec::new();

  for placed in left {
    let Ok(stands) = status_of(root, &recorded, &placed, user);

    standing_of.push((placed, stands));
  }

  Ok(Pending {
    left: standing_of,
    unread,
  })
}

fn pending_answered(root: &Path) -> Result<BTreeSet<String>, Unapplied> {
  let Ok(under) = sweeping::beside(root);
  let Ok(mut answered) = sweeping::all_claimed(EVERY);

  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(under.join(sweeping::ON_PURPOSE)),
  ) {
    Ok(said) => {
      let Ok(on_purpose) = sweeping::on_purpose(&said);

      answered.extend(on_purpose);
    }
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Unapplied::Read(under.join(sweeping::ON_PURPOSE), fault));
      }
    },
  }

  Ok(answered)
}

fn status_of(
  root: &Path,
  recorded: &[Recorded],
  placed: &Left,
  user: User<'_>,
) -> Result<Standing, Never> {
  Ok(match placed {
    Left::Program(live) => {
      let Ok(owned) = LocalPacman::run(owner(Path::new(live)));
      let Ok(stands) = status(
        Path::new(live),
        Known::Compiled,
        Written::Always,
        owned,
        user,
      );

      stands
    }
    Left::File { declared, written } => {
      let Ok(on) = install::on_machine(declared, user);
      let Ok(owned) = LocalPacman::run(owner(Path::new(&on)));
      let Ok(versions) = versions(root, recorded, declared);
      let Ok(stands) = status(
        Path::new(&on),
        Known::Versions(&versions),
        *written,
        owned,
        user,
      );

      stands
    }
    Left::Enabled(unit) => return unit_status(unit, UnitState::Enabled),
    Left::Masked(unit) => return unit_status(unit, UnitState::Masked),
  })
}

enum UnitState {
  Enabled,
  Masked,
}

fn unit_status(unit: &str, expected: UnitState) -> Result<Standing, Never> {
  let Ok((enabled, _active)) = machine::unit_state(unit);

  Ok(match (expected, enabled.as_str()) {
    (UnitState::Enabled, "enabled") | (UnitState::Masked, "masked") => Standing::Left,
    (UnitState::Enabled | UnitState::Masked, _) => Standing::Gone,
  })
}

#[derive(Debug)]
pub enum Unread {
  NotShown(String),
  NotAManifest(String, Unapplied),
}

impl std::fmt::Display for Unread {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unread::NotShown(commit) => write!(
        to,
        "generation {commit} is a commit this tree cannot show, so what it placed is not known"
      ),
      Unread::NotAManifest(commit, fault) => {
        write!(
          to,
          "generation {commit} carried a manifest this cannot read: {fault}"
        )
      }
    }
  }
}

fn recorded(root: &Path) -> Result<(Vec<Recorded>, Vec<Unread>), Unapplied> {
  let kept = generations::read(Path::new(generations::KEPT))?;
  let commits: BTreeSet<String> = kept.into_iter().map(|one| one.commit).collect();
  recorded_continued(root, commits)
}

fn recorded_continued(
  root: &Path,
  commits: BTreeSet<String>,
) -> Result<(Vec<Recorded>, Vec<Unread>), Unapplied> {
  let mut recorded = Vec::new();
  let mut unread = Vec::new();

  for commit in commits {
    let Ok(desktop) = shown(root, generations::Commit(&commit), crate::manifest::MARK);
    let Ok(quirks) = shown(root, generations::Commit(&commit), machines::AT);

    match desktop {
      Some(desktop_2) => match as_manifest(&desktop_2, quirks.as_deref()) {
        Ok(manifest) => recorded.push(Recorded { commit, manifest }),
        Err(fault) => unread.push(Unread::NotAManifest(commit, fault)),
      },
      None => unread.push(Unread::NotShown(commit)),
    }
  }

  Ok((recorded, unread))
}

fn as_manifest(desktop: &[u8], quirks: Option<&[u8]>) -> Result<Manifest, Unapplied> {
  let decode = |path: &str, fault| {
    Unapplied::Read(
      PathBuf::from(path),
      std::io::Error::new(std::io::ErrorKind::InvalidData, fault),
    )
  };
  let desktop_text =
    std::str::from_utf8(desktop).map_err(|fault| decode(crate::manifest::MARK, fault))?;
  let read = Manifest::read_as(desktop_text, Reading::Recorded)?;

  let mine = match quirks {
    Some(held) => {
      let text = std::str::from_utf8(held).map_err(|fault| decode(machines::AT, fault))?;

      machines::here(text, Path::new(machines::FIRMWARE))?
    }
    None => String::new(),
  };

  read.and_as(Configuration(machines::AT), &mine, Reading::Recorded)
}

fn versions(root: &Path, recorded: &[Recorded], declared: &str) -> Result<Vec<Vec<u8>>, Never> {
  let mut found = Vec::new();

  for one in recorded {
    let Ok(files) = one.manifest.of(Section::Files);

    'files: for entry in files {
      let Ok(same) = whoevers(entry);

      match UpToDate::contents(same.as_bytes(), declared.as_bytes()) {
        Ok(UpToDate::Yes) => {}
        Ok(UpToDate::No) => continue 'files,
      }

      let source = format!("files/{}", entry.trim_start_matches('/'));
      let Ok(shipped) = shown(root, generations::Commit(&one.commit), &source);

      found.extend(shipped);
    }
  }

  Ok(found)
}

fn shown(
  root: &Path,
  commit: generations::Commit<'_>,
  path: &str,
) -> Result<Option<Vec<u8>>, Never> {
  let Ok(git) = Program::Git.name();

  let said = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) = console_device_external_programs::command_for(git);
      prepared_command
    }
    .arg("-C")
    .arg(root)
    .args(["show", &format!("{}:{path}", commit.0)]),
  );

  Ok(match said {
    Ok(answer) => match answer.status.code() {
      Some(0) => Some(answer.stdout),
      Some(_) | None => None,
    },
    Err(_would_not_start) => None,
  })
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;

  pub(crate) type Failure = Box<dyn std::error::Error>;

  fn manifest(said: &str) -> Result<Manifest, Failure> {
    let manifest = Manifest::read(said)?;

    Ok(manifest)
  }

  fn recorded(said: &str) -> Result<Recorded, Failure> {
    let manifest = manifest(said)?;

    Ok(Recorded {
      commit: "a1b2c3d".to_string(),
      manifest,
    })
  }

  pub(crate) fn a_machine(named: &str) -> Result<PathBuf, Failure> {
    let at = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(&format!("pruning-{named}")),
    )?;

    Ok(at)
  }

  pub(crate) fn place_file(at: &Path, held: &[u8]) -> Result<(), Failure> {
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      at, held,
    ))?;

    Ok(())
  }

  fn status_with(
    on: &Path,
    versions: &[Vec<u8>],
    written: Written,
    owned: Ownership,
  ) -> Result<Standing, Never> {
    super::status(on, Known::Versions(versions), written, owned, User("ada"))
  }

  #[test]
  fn what_a_recorded_commit_named_and_today_does_not_is_left() -> Result<(), Failure> {
    let recorded = recorded(
      "[build]\nfiles-panel\nfiles\n\n[files]\n/etc/old.conf\n\n[services]\nold.service\n\n[masked]\nmako.service\n",
    )?;
    let then = [recorded];
    let now = manifest("[build]\nfiles\n")?;
    let Ok(left) = leftovers(&then, &now, &BTreeSet::new());

    assert_eq!(
      left,
      vec![
        Left::File {
          declared: "/etc/old.conf".to_string(),
          written: Written::Always
        },
        Left::Program("/usr/local/bin/files-panel".to_string()),
        Left::Enabled("old.service".to_string()),
        Left::Masked("mako.service".to_string()),
      ]
    );

    Ok(())
  }

  #[test]
  fn a_name_a_migration_or_a_reason_answers_for_is_not_taken_here() -> Result<(), Failure> {
    let recorded = recorded("[build]\nfiles-panel\nviewer-panel\n")?;
    let then = [recorded];
    let answered = BTreeSet::from(["/usr/local/bin/files-panel".to_string()]);
    let now = manifest("")?;
    let Ok(left) = leftovers(&then, &now, &answered);

    assert_eq!(
      left,
      vec![Left::Program("/usr/local/bin/viewer-panel".to_string())]
    );

    Ok(())
  }

  #[test]
  fn a_package_leaving_the_manifest_is_pacmans_and_not_this() -> Result<(), Failure> {
    let recorded = recorded("[packages]\ngrim\n")?;
    let then = [recorded];
    let now = manifest("")?;
    let Ok(left) = leftovers(&then, &now, &BTreeSet::new());

    assert!(left.is_empty());

    Ok(())
  }

  #[test]
  fn a_program_that_moved_between_sections_is_still_there_and_not_left() -> Result<(), Failure> {
    let recorded = recorded("[files]\n/usr/local/bin/launcher\n")?;
    let then = [recorded];
    let now = manifest("[build]\nlauncher\n")?;
    let Ok(left) = leftovers(&then, &now, &BTreeSet::new());

    assert!(left.is_empty());

    Ok(())
  }

  #[test]
  fn a_home_path_is_the_same_file_whoever_the_home_was_written_for() -> Result<(), Failure> {
    let recorded = recorded("[files]\n/home/@user@/.config/wofi/config\n")?;
    let then = [recorded];
    let now = manifest("")?;
    let Ok(left) = leftovers(&then, &now, &BTreeSet::new());

    assert_eq!(
      left,
      vec![Left::File {
        declared: "/home/@user@/.config/wofi/config".to_string(),
        written: Written::Always
      }]
    );

    Ok(())
  }

  #[test]
  fn the_once_policy_survives_earlier_and_later_home_aliases() -> Result<(), Failure> {
    let first = recorded("[files]\n/home/ada/.settings\n")?;
    let once = recorded("[files]\n/home/@user@/.settings once\n")?;
    let last = recorded("[files]\n/home/grace/.settings\n")?;
    let now = manifest("")?;
    let Ok(left) = leftovers(&[first, once, last], &now, &BTreeSet::new());

    assert_eq!(
      left,
      [Left::File {
        declared: "/home/@user@/.settings".to_owned(),
        written: Written::Once,
      }]
    );

    Ok(())
  }

  #[test]
  fn a_generation_from_before_once_had_its_name_is_still_read() -> Result<(), Failure> {
    let desktop = b"[files]\n/etc/plasmalogin.conf.d/zz-steamos-autologin.conf theirs\n";

    let manifest = as_manifest(desktop, None)?;
    let Ok(written) = manifest.write_policy("/etc/plasmalogin.conf.d/zz-steamos-autologin.conf");

    assert_eq!(written, Written::Once);

    Ok(())
  }

  #[test]
  fn a_generation_with_invalid_text_cannot_authorize_pruning() {
    let unread = as_manifest(b"[files]\n/etc/old\xff.conf\n", None);

    assert!(
      matches!(unread, Err(Unapplied::Read(_, fault)) if fault.kind() == std::io::ErrorKind::InvalidData)
    );
  }

  #[test]
  fn a_file_still_holding_what_was_shipped_is_taken_into_the_attic() -> Result<(), Failure> {
    let machine = a_machine("shipped")?;
    let on = machine.join("etc/old.conf");
    let attic = machine.join("attic");

    place_file(&on, b"hello ada\n")?;

    let Ok(stands) = status_with(
      &on,
      &[b"hello @user@\n".to_vec()],
      Written::Always,
      Ownership::Unowned,
    );

    assert_eq!(stands, Standing::Left);

    let under = take(&on, &attic)?;

    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(&on)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound),
      "{} is still where the manifest stopped naming it",
      on.display()
    );
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&under),
    )?;

    assert_eq!(held, b"hello ada\n".to_vec());

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn taking_a_path_with_a_parent_component_leaves_the_attic_untouched() -> Result<(), Failure> {
    let machine = a_machine("attic-parent")?;
    let live = machine.join("etc/old.conf");
    let attic = machine.join("attic");
    place_file(&live, b"still here")?;
    let mut invalid_name = machine.clone().into_os_string();
    invalid_name.push("/etc/../etc/old.conf");
    let invalid = PathBuf::from(invalid_name);
    let taken = take(&invalid, &attic);

    assert!(matches!(taken, Err(Unapplied::Pruning(at, _)) if at == invalid));
    let live_metadata = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(&live),
    )?;

    assert!(live_metadata.is_file());
    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(&attic)), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_directory_at_the_destination_does_not_take_the_file_inside_it() -> Result<(), Failure> {
    let machine = a_machine("attic-destination")?;
    let live = machine.join("etc/old.conf");
    let attic = machine.join("attic");
    let archived = prepare_archived(&live)?;
    let destination = attic.join(archived);
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::create_folders(&destination),
    )?;
    let taken = take(&live, &attic);

    assert!(matches!(taken, Err(Unapplied::Pruning(at, _)) if at == live));
    let live_metadata = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(&live),
    )?;

    assert!(live_metadata.is_file());
    assert!(
      matches!(console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(destination.join("old.conf"))), Err(fault) if fault.kind() == std::io::ErrorKind::NotFound)
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(machine),
    )?;

    Ok(())
  }

  #[cfg(test)]
  fn prepare_archived(live: &PathBuf) -> Result<AtticEntry<'_>, Failure> {
    place_file(live, b"still here")?;
    let archived = AtticEntry::from_live(live)?;
    Ok(archived)
  }

  #[test]
  fn a_file_edited_since_it_was_placed_is_reported_and_left() -> Result<(), Failure> {
    let machine = a_machine("edited")?;
    let on = machine.join("etc/old.conf");

    place_file(&on, b"what somebody wrote\n")?;

    let Ok(stands) = status_with(
      &on,
      &[b"what was shipped\n".to_vec()],
      Written::Always,
      Ownership::Unowned,
    );

    assert_eq!(stands, Standing::Edited);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_file_no_recorded_commit_can_show_is_not_known_to_be_ours() -> Result<(), Failure> {
    let machine = a_machine("unshown")?;
    let on = machine.join("etc/old.conf");

    place_file(&on, b"anything\n")?;

    assert_eq!(
      status_with(&on, &[], Written::Always, Ownership::Unowned),
      Ok(Standing::Edited)
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_file_a_package_owns_or_something_else_writes_is_kept() -> Result<(), Failure> {
    let machine = a_machine("kept")?;
    let on = machine.join("etc/old.conf");
    let shipped = [b"shipped\n".to_vec()];

    place_file(&on, b"shipped\n")?;

    assert_eq!(
      status_with(&on, &shipped, Written::Always, Ownership::Owned),
      Ok(Standing::Packaged)
    );
    assert_eq!(
      status_with(&on, &shipped, Written::Once, Ownership::Unowned),
      Ok(Standing::WrittenOnce)
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_path_whose_owner_could_not_be_asked_is_kept_and_not_taken() -> Result<(), Failure> {
    let machine = a_machine("unknown")?;
    let on = machine.join("etc/old.conf");
    let shipped = [b"shipped\n".to_vec()];

    place_file(&on, b"shipped\n")?;

    assert_eq!(
      status_with(&on, &shipped, Written::Always, Ownership::Unknown),
      Ok(Standing::OwnerUnknown)
    );

    let Ok(program) = super::status(
      &on,
      Known::Compiled,
      Written::Always,
      Ownership::Unknown,
      User("ada"),
    );

    assert_eq!(program, Standing::OwnerUnknown);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_file_already_gone_is_nothing_to_do() -> Result<(), Failure> {
    let machine = a_machine("gone")?;

    assert_eq!(
      status_with(
        &machine.join("etc/old.conf"),
        &[],
        Written::Always,
        Ownership::Unowned
      ),
      Ok(Standing::Gone)
    );

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }

  #[test]
  fn a_program_is_taken_whatever_it_holds_when_no_package_owns_it() -> Result<(), Failure> {
    let machine = a_machine("program")?;
    let on = machine.join("usr/local/bin/files-panel");

    place_file(&on, b"\x7fELF")?;

    let Ok(stands) = super::status(
      &on,
      Known::Compiled,
      Written::Always,
      Ownership::Unowned,
      User("ada"),
    );

    assert_eq!(stands, Standing::Left);

    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::remove_folder_tree(&machine),
    )?;

    Ok(())
  }
}
