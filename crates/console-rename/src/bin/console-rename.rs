//! Change a name everywhere this tree writes it.
//!
//!     console-rename console-music console-music
//!
//! Sweeps both spellings through every tracked file, moves the directories and
//! files whose own names carry it, and writes a migration claiming any path
//! that moved under `files/` -- because an apply installs a name and has never
//! removed one, so a renamed file lands beside the old one rather than instead
//! of it.
//!
//! It does not commit and it does not write the migration's argument. Read the
//! diff: a sweep through prose is a sweep through sentences that were true
//! about the old name, and some of those want rewriting rather than renaming.
//! `crates/console-rename/src/lib.rs` argues for the rest.

use console_core_arguments::{Command, Operands, Reason, ValidationError};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_atomic_writes::{LocalFiles, run_shared};
use console_core_computer_concepts::Equality;
use console_core_external_programs::Program;
use console_core_never::Never;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_wall_clock::wall_time;
use console_rename::{Moved, Renaming, installed, renamed_path, stub, through, written_at};
use console_repository::tracked::tracked;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const NAMES: [&str; 2] = ["OLD", "NEW"];

const COMMAND: Command = Command {
  name: "console-rename",
  about: "change the name OLD to NEW everywhere this tree writes it",
  flags: &[],
  operands: Operands::Named(&NAMES),
};

fn names(said: &[String]) -> Result<(String, String), ValidationError> {
  let line = console_core_arguments::read(&COMMAND, said)?;
  let [old, new] = line.exactly(NAMES)?;
  let blank = NAMES
    .iter()
    .zip([old, new])
    .find(|(_, name)| name.trim().is_empty());

  match blank {
    None => Ok((old.clone(), new.clone())),
    Some((of, name)) => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of,
        value: name.clone(),
      });

      Err(refusal)
    }
  }
}

fn main() -> ExitCode {
  let said: Vec<String> = std::env::args().skip(1).collect();
  let (old, new) = match names(&said) {
    Ok(names) => names,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let root = match console_repository::LocalFiles::run(console_repository::root()) {
    Ok(root) => root,
    Err(fault) => {
      eprintln!("console-rename: {fault}");

      return ExitCode::FAILURE;
    }
  };

  let files: Vec<PathBuf> = match console_repository::tracked::LocalPrograms::run(tracked(&root))
  {
    Ok(names) => {
      #[cfg_attr(
        dylint_lib = "explicit086_no_climbing_join",
        expect(
          explicit086_no_climbing_join,
          reason = "tracked checks each path component before returning paths relative to the checkout root"
        )
      )]
      let paths = names.iter().map(|name| root.join(name)).collect();

      paths
    }
    Err(fault) => {
      eprintln!("console-rename: {fault}, so nothing was renamed");

      return ExitCode::FAILURE;
    }
  };

  let renaming = Renaming {
    old: &old,
    new: &new,
  };
  let Ok(written) = sweep(&files, renaming);
  let Ok(moved) = move_files(&root, &files, renaming);
  let Ok(sweeping) = claims(&root, &moved);

  println!("{written} files say the new name");

  let Ok(()) = main_moved(&root, &moved, &sweeping);

  ExitCode::SUCCESS
}

fn main_moved(root: &PathBuf, moved: &[Moved], sweeping: &[String]) -> Result<(), Never> {
  for held in moved {
    println!("moved {} to {}", held.from.display(), held.to.display());
  }

  match sweeping.len() {
    0 => {}
    1.. => {
      let Ok(now) = run_shared(wall_time(), &SystemWallClock);
      let Ok(since_epoch) = now.since_epoch_or_zero();
      let Ok(()) = wrote(root, sweeping, since_epoch.as_secs());
    }
  }

  Ok(())
}

fn sweep(files: &[PathBuf], renaming: Renaming<'_>) -> Result<u32, Never> {
  let mut written: u32 = 0;

  for at in files {
    let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at),
    ) {
      Ok(said) => said,
      Err(_it_is_not_text_or_it_is_gone) => continue,
    };

    let Ok(swept) = through(&said, renaming);

    match Equality::from(swept == said) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    let Ok(()) = sweep_for_files(&mut written, at, &swept);
  }

  Ok(written)
}

fn sweep_for_files(written: &mut u32, at: &PathBuf, swept: &str) -> Result<(), Never> {
  match LocalFiles::run(console_core_atomic_writes::whole(at, swept.as_bytes())) {
    Ok(()) => *written = written.within_limits_add(1),
    Err(fault) => eprintln!("console-rename: {}: {fault}", at.display()),
  }

  Ok(())
}

fn move_files(
  root: &Path,
  files: &[PathBuf],
  renaming: Renaming<'_>,
) -> Result<Vec<Moved>, Never> {
  let mut moved = Vec::new();
  let mut done: BTreeSet<PathBuf> = BTreeSet::new();

  for at in files {
    'over_ancestors: for held in at.ancestors() {
      let Ok(landing) = renamed_path(held, renaming);

      let new_path = match landing {
        Some(path) => path,
        None => continue 'over_ancestors,
      };
      let target = match done.insert(held.to_path_buf()).then_some(new_path) {
        Some(path) => path,
        None => continue 'over_ancestors,
      };
      let Ok(went) = git_mv(root, held, &target);

      match went {
        Went::Moved => moved.push(Moved {
          from: held.to_path_buf(),
          to: target,
        }),
        Went::Stayed => {}
      }
    }
  }

  Ok(moved)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Went {
  Moved,
  Stayed,
}

impl From<bool> for Went {
  fn from(moved: bool) -> Self {
    match moved {
      true => Self::Moved,
      false => Self::Stayed,
    }
  }
}

fn git_mv(root: &Path, from: &Path, to: &Path) -> Result<Went, Never> {
  let Ok(mut asking) = Program::Git.command();

  asking.arg("-C").arg(root).arg("mv").arg(from).arg(to);

  match console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut asking,
  ) {
    Ok(done) => Ok(Went::from(done.success())),
    Err(fault) => {
      eprintln!("console-rename: moving {}: {fault}", from.display());

      Ok(Went::Stayed)
    }
  }
}

fn claims(root: &Path, moved: &[Moved]) -> Result<Vec<String>, Never> {
  let mut claims = Vec::new();

  for held in moved {
    let Ok(was) = installed(root, &held.from);

    match was {
      Some(was_2) => claims.push(was_2),
      None => {}
    }
  }

  Ok(claims)
}

fn wrote(root: &Path, sweeping: &[String], when: u64) -> Result<(), Never> {
  let Ok(at) = written_at(root, when);
  let Ok(said) = stub(sweeping, when);

  match LocalFiles::run(console_core_atomic_writes::whole(&at, said.as_bytes())) {
    Ok(()) => {
      println!(
        "wrote {} -- the reason in it is yours to write, and it runs once history.rs lists it",
        at.display()
      );

      Ok(())
    }
    Err(fault) => {
      eprintln!("console-rename: {}: {fault}", at.display());

      Ok(())
    }
  }
}
