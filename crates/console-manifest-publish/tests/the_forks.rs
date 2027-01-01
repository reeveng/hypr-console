//! The boundary between what is ours and what is someone else's, asked of the
//! tree rather than of a fixture.  `tree.rs` proves that `is_fork` answers the
//! way it is written to. That is not the fault this desktop has actually had.
//! Twice now the list and the tree have simply stopped describing each other --
//! a binary renamed while `FORKS` kept the old path, so the list protected a
//! file no one had and the new one was carried; a source directory brought in
//! with nothing naming it at all -- and in both cases every unit test went on
//! passing, because the list was consistent with itself.  So these ask the two
//! of them together. Every compiled program in `files/` has to be a fork the
//! list names; every fork the list names has to be a thing that is there; and
//! the manifest has to name each one in a form the exporter can recognise,
//! because the exporter must reject it when making the copy.  They run in the
//! published copy too -- `console-manifest-publish` builds it and runs the
//! suite inside it -- so each one says what it means there as well, which is
//! the opposite: none of it should have arrived.

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::reject::*;
use std::error::Error;
use std::path::{Path, PathBuf};

use console_manifest_publish::tree::{FORKS, Fork, VENDORED, binary_forks, is_fork, manifest};
use console_operating_system_relative_paths::{InvalidRelativePath, RelativePath};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

enum Checkout {
  Private,
  Published,
}

fn checkout() -> Result<Checkout, std::io::Error> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_read_only(Path::new(ROOT).join("docs/forks.md")),
  ) {
    Ok(_marker) => Ok(Checkout::Published),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => Ok(Checkout::Private),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn in_the_tree(fork: &str) -> Result<PathBuf, InvalidRelativePath> {
  let relative = RelativePath::new(Path::new(fork.trim_start_matches('/')))?;

  Ok(Path::new(ROOT).join("files").join(relative))
}

fn as_tracked(path: &Path) -> Result<String, std::io::Error> {
  let root = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(&Path::new(ROOT)),
  )?;
  let path_2 = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(&path),
  )?;

  let relative = match path_2.strip_prefix(&root) {
    Ok(inside) => inside,
    Err(_outside) => path_2.as_path(),
  };

  relative.to_str().map(str::to_owned).ok_or_else(|| {
    std::io::Error::new(
      std::io::ErrorKind::InvalidData,
      format!("path is not UTF-8: {relative:?}"),
    )
  })
}

fn loose_programs(programs: &[PathBuf]) -> Result<Vec<String>, Box<dyn Error>> {
  let mut loose = Vec::new();

  for path in programs {
    let name = as_tracked(path)?;
    let Ok(fork) = is_fork(&name);

    match fork {
      Fork::No => loose.push(name),
      Fork::Yes => {}
    }
  }

  Ok(loose)
}

#[test]
fn every_compiled_program_in_the_tree_is_a_fork_the_list_names() -> Result<(), Box<dyn Error>> {
  let Ok(programs) = prepare_programs();
  let checkout = checkout()?;

  match checkout {
    Checkout::Published => {
      assert!(
        programs.is_empty(),
        "the published copy carries compiled programs: {programs:?}. Every one of them is \
                 someone else's work published without its source."
      );

      return Ok(());
    }
    Checkout::Private => {}
  }

  let loose = loose_programs(&programs)?;

  assert!(
    loose.is_empty(),
    "these are compiled programs in files/ that console_manifest_publish::tree does not exclude, so \
         the public copy would carry them: {loose:?}. Either add the path to FORKS, or do not \
         check a binary in."
  );

  Ok(())
}

#[cfg(test)]
fn prepare_programs() -> Result<Vec<PathBuf>, console_core_never::Never> {
  let Ok(under) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::files(&Path::new(ROOT).join("files")),
  );
  let programs: Vec<PathBuf> = under
    .into_iter()
    .reject(|path| !match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(path),
    ) {
      Ok(held) => held.starts_with(b"\x7fELF"),
      Err(_unread) => false,
    })
    .collect();
  Ok(programs)
}

fn present(checkout: &Checkout, fork: &str) -> Result<(), Box<dyn Error>> {
  let at = in_the_tree(fork)?;
  let opened = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_read_only(&at),
  );

  match (checkout, opened) {
    (Checkout::Published, Err(fault)) => missing_fork(fault),
    (Checkout::Published, Ok(_)) => Err(Box::from(format!(
      "the published copy still carries {fork}"
    ))),
    (Checkout::Private, Ok(_)) => Ok(()),
    (Checkout::Private, Err(fault)) => Err(Box::from(format!(
      "FORKS names {fork}, but {} cannot be opened: {fault}",
      at.display()
    ))),
  }
}

fn missing_fork(fault: std::io::Error) -> Result<(), Box<dyn Error>> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Box::new(fault)),
  }
}

#[test]
fn every_fork_the_list_names_is_a_file_that_is_there() -> Result<(), Box<dyn Error>> {
  let checkout = checkout()?;

  for fork in FORKS {
    present(&checkout, fork)?;
  }

  Ok(())
}

#[test]
fn every_vendored_crate_the_list_names_is_a_directory_with_something_in_it()
-> Result<(), Box<dyn Error>> {
  for source in VENDORED {
    let relative = RelativePath::new(Path::new(source))?;
    let at = Path::new(ROOT).join(relative);
    let mut under = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory(&at),
    )?;
    let first = under.next().transpose()?;

    assert!(
      first.is_some(),
      "{source} is named as someone else's work and holds nothing"
    );
  }

  Ok(())
}

#[test]
fn a_vendored_fork_keeps_the_licence_it_came_with() -> Result<(), Box<dyn Error>> {
  for source in VENDORED {
    let crate_name = Path::new(source)
      .file_name()
      .ok_or("vendored source path has no crate name")?;
    let license = Path::new(ROOT)
      .join("docs/third-party")
      .join(crate_name)
      .with_extension("txt");
    let terms = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&license),
    )?;

    assert!(!terms.trim().is_empty(), "{} is empty", license.display());
  }

  Ok(())
}

#[test]
fn the_real_manifest_names_every_fork_in_a_form_the_exporter_recognises()
-> Result<(), Box<dyn Error>> {
  let held = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(Path::new(ROOT).join("desktop.conf")),
  )?;
  let checkout = checkout()?;

  let published = exported_manifest(checkout, held)?;
  let (files, elsewhere) = published
    .split_once("[elsewhere]")
    .ok_or("the exported manifest needs an [elsewhere] section")?;

  check_exported_forks((files, elsewhere))
}

fn exported_manifest(checkout: Checkout, held: String) -> Result<String, Box<dyn Error>> {
  let published = match checkout {
    Checkout::Published => held,
    Checkout::Private => {
      for fork in FORKS {
        let _declared = held
          .lines()
          .find(|line| line.trim() == fork)
          .ok_or_else(|| {
            format!("desktop.conf needs {fork} on a line of its own for the exporter")
          })?;
      }

      let Ok(written) = manifest(&held);

      written
    }
  };
  Ok(published)
}

fn check_exported_forks((files, elsewhere): (&str, &str)) -> Result<(), Box<dyn Error>> {
  for fork in FORKS {
    let installed = files.lines().find(|line| line.trim() == fork);

    match (installed, elsewhere.find(fork)) {
      (Some(_), _) => {
        return Err(Box::from(format!(
          "the published manifest still has {fork} in [files]"
        )));
      }
      (None, None) => {
        return Err(Box::from(format!(
          "the published manifest does not say where {fork} went"
        )));
      }
      (None, Some(_)) => {}
    }
  }

  Ok(())
}

fn tracked_names() -> Result<Vec<String>, Box<dyn Error>> {
  let paths = console_repository::tracked::LocalPrograms::run(
    console_repository::tracked::tracked(Path::new(ROOT)),
  )?;

  paths
    .iter()
    .map(|file| {
      file
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("tracked path is not UTF-8: {file:?}"))
    })
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

#[test]
fn nothing_a_fork_owns_survives_being_carried() -> Result<(), Box<dyn Error>> {
  let checkout = checkout()?;

  match checkout {
    Checkout::Published => return Ok(()),
    Checkout::Private => {}
  }

  let tracked = tracked_names()?;

  assert!(
    !tracked.is_empty(),
    "git listed nothing, so this test asked nothing"
  );

  let Ok(kept) = binary_forks(tracked.clone());

  assert_eq!(
    kept.len(),
    tracked.len().within_limits_subtract(FORKS.len()),
    "the exporter rejected a number of files the list does not account for"
  );

  check_kept(&kept)
}

#[cfg(test)]
fn check_kept(kept: &[String]) -> Result<(), Box<dyn Error>> {
  for name in kept {
    for fork in FORKS {
      assert_ne!(
        name.as_str(),
        fork.trim_start_matches('/'),
        "a fork binary survived being carried"
      );
      assert!(!name.ends_with(fork), "{name} survived being carried");
    }
  }

  Ok(())
}
