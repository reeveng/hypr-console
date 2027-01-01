//! Every source file under a crate's `src/` is one the compiler reads.
//!
//! A file no `mod` names is not code as far as cargo is concerned: it is never
//! built, so no rule in `tools/explicit-rust` ever reads it and no test ever
//! runs it, and it sits in the tree looking exactly like the files beside it.
//! Two of them rode into `console-bus-freedesktop` on a vocabulary sweep with an `unwrap`
//! on nearly every line, and nothing could have said so, because every gate
//! this workspace has goes through the compiler and the compiler was never
//! shown them.
//!
//! So the walk is done here, the way rustc does it: from each target's root,
//! along every `mod` it declares, to the file that declaration means. What is
//! left under `src/` afterwards is a file nobody compiles.

use console_core_iteration::reject::*;
use std::collections::BTreeSet;
use std::error::Error;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::whole;
use console_core_computer_concepts::Membership;
use console_core_iteration::Step;
use console_core_never::Never;
use console_operating_system_relative_paths::RelativePath;
use console_repository::root;

fn declared_path(base: &Path, name: &str) -> Result<PathBuf, Never> {
  Ok(base.join(name))
}

#[doc = "With automatic discovery off, a declared binary's siblings may be modules."]
fn roots(at: &Path) -> Result<Vec<PathBuf>, Never> {
  let mut found = vec![at.join("src/lib.rs"), at.join("src/main.rs")];

  let bins = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(at.join("src/bin")),
  ) {
    Ok(bins) => bins.flatten().map(|entry| entry.path()).collect(),
    Err(_no_programs) => Vec::new(),
  };

  let Ok(manifest) = roots_manifest(at);

  let explicit_only = manifest
    .lines()
    .any(|line| line.trim() == "autobins = false");

  match Membership::from(explicit_only) {
    Membership::Included => {}
    Membership::Excluded => {
      let Ok(()) = roots_bin(&mut found, bins);
    }
  }

  let Ok(()) = declared_roots(at, &manifest, &mut found);

  Ok(
    found
      .into_iter()
      .reject(|path| {
        !console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::metadata(path),
        )
        .is_ok_and(|metadata| metadata.is_file())
      })
      .collect(),
  )
}

fn declared_roots(at: &Path, manifest: &str, found: &mut Vec<PathBuf>) -> Result<(), Never> {
  for line in manifest.lines().map(str::trim) {
    match line
      .strip_prefix("path")
      .map(str::trim)
      .and_then(|rest| rest.strip_prefix('='))
    {
      Some(named) => {
        let Ok(path) = declared_path(at, named.trim().trim_matches('"'));
        found.push(path);
      }
      None => {}
    }
  }

  Ok(())
}

fn roots_bin(found: &mut Vec<PathBuf>, bins: Vec<PathBuf>) -> Result<(), Never> {
  for bin in bins {
    let inspected = LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(&bin));

    match inspected {
      Ok(metadata) => match DirectoryEntry::from(metadata.is_dir()) {
        DirectoryEntry::Directory => found.push(bin.join("main.rs")),
        DirectoryEntry::File => found.push(bin),
      },
      Err(_metadata) => found.push(bin),
    }
  }

  Ok(())
}

fn roots_manifest(at: &Path) -> Result<String, Never> {
  Ok(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(at.join("Cargo.toml")),
    ) {
      Ok(manifest) => manifest,
      Err(_no_manifest) => String::new(),
    },
  )
}

fn declared(line: &str) -> Result<Option<&str>, Never> {
  let line_2 = line.trim();
  let line_3 = match line_2.strip_prefix("pub") {
    Some(rest) => {
      let Ok(selected_strip_prefix) = declared_strip_prefix(rest);
      selected_strip_prefix
    }
    None => line_2,
  };

  let named = line_3
    .trim_start()
    .strip_prefix("mod ")
    .and_then(|rest| rest.trim().strip_suffix(';'))
    .map(|named| named.trim().trim_start_matches("r#"));

  Ok(named)
}

fn declared_strip_prefix(rest: &str) -> Result<&str, Never> {
  Ok(match rest.trim_start().strip_prefix('(') {
    Some(scoped) => match scoped.split_once(')') {
      Some((_scope, after)) => after,
      None => rest,
    },
    None => rest,
  })
}

fn moved(line: &str) -> Result<Option<&str>, Never> {
  let path = line
    .trim()
    .strip_prefix("#[path")
    .and_then(|rest| rest.split('"').nth(1));

  Ok(path)
}

fn beneath(file: &Path, roots: &[PathBuf]) -> Result<PathBuf, Never> {
  let Ok(holding) = containing_directory(file);
  let stem = file
    .file_stem()
    .and_then(|it| it.to_str())
    .reject(|_| roots.iter().any(|root| root == file));

  match stem {
    Some("mod") | None => Ok(holding),
    Some(name) => match RelativePath::new(Path::new(name)) {
      Ok(relative) => Ok(holding.join(relative)),
      Err(_no_directory_stem) => Ok(holding),
    },
  }
}

fn containing_directory(file: &Path) -> Result<PathBuf, Never> {
  Ok(match file.parent() {
    Some(holding) => holding.to_path_buf(),
    None => PathBuf::new(),
  })
}

#[doc = "Explicit path attributes add roots so child modules resolve beside the selected file."]
fn children(file: &Path, roots: &mut Vec<PathBuf>) -> Result<Vec<PathBuf>, Never> {
  let said = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(file),
  ) {
    Ok(said) => said,
    Err(_unread) => return Ok(Vec::new()),
  };
  let Ok(holding) = containing_directory(file);
  let Ok(under) = beneath(file, roots);
  let mut modules = Modules {
    holding,
    under,
    roots,
    found: Vec::new(),
    elsewhere: None,
  };

  for line in said.lines() {
    let Ok(()) = modules.read(line);
  }

  Ok(
    modules
      .found
      .into_iter()
      .reject(|candidate| {
        !console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::metadata(candidate),
        )
        .is_ok_and(|metadata| metadata.is_file())
      })
      .collect(),
  )
}

struct Modules<'roots, 'text> {
  holding: PathBuf,
  under: PathBuf,
  roots: &'roots mut Vec<PathBuf>,
  found: Vec<PathBuf>,
  elsewhere: Option<&'text str>,
}

impl<'text> Modules<'_, 'text> {
  fn read(&mut self, line: &'text str) -> Result<(), Never> {
    let included = line
      .trim()
      .strip_prefix("include!(\"")
      .and_then(|literal| literal.strip_suffix("\");"));

    let Ok(()) = children_for_line(&self.holding, &mut self.found, included);

    let Ok(attribute) = moved(line);
    let Ok(named) = declared(line);

    match (attribute, named) {
      (Some(path), _) => self.elsewhere = Some(path),
      (None, Some(name)) => return self.module(name),
      (None, None) => match PrefixMatch::from(line.trim_start().starts_with("#[")) {
        PrefixMatch::Found => {}
        PrefixMatch::NotFound => self.elsewhere = None,
      },
    }

    Ok(())
  }

  fn module(&mut self, name: &str) -> Result<(), Never> {
    match self.elsewhere.take() {
      Some(path) => {
        let Ok(resolved) = declared_path(&self.holding, path);

        self.roots.push(resolved.clone());
        self.found.push(resolved);
      }
      None => match RelativePath::new(Path::new(name)) {
        Ok(directory) => {
          let source = format!("{name}.rs");
          let Ok(resolved) = declared_path(&self.under, &source);

          self.found.push(resolved);
          self.found.push(self.under.join(directory).join("mod.rs"));
        }
        Err(_outside_module_tree) => {}
      },
    }

    Ok(())
  }
}

fn children_for_line(
  holding: &PathBuf,
  found: &mut Vec<PathBuf>,
  included: Option<&str>,
) -> Result<(), Never> {
  match included {
    Some(source) => {
      let Ok(resolved) = declared_path(holding, source);
      found.push(resolved);
    }
    None => {}
  }

  Ok(())
}

fn compiled(at: &Path) -> Result<BTreeSet<PathBuf>, Never> {
  let Ok(seen) = compiled_seen(at);

  Ok(match seen {
    Ok(seen_2) => seen_2,
    Err(_endless) => BTreeSet::new(),
  })
}

fn compiled_seen(
  at: &Path,
) -> Result<Result<BTreeSet<PathBuf>, console_core_iteration::Endless>, Never> {
  let Ok(targets) = roots(at);
  Ok(console_core_iteration::iterate(
    (BTreeSet::new(), targets.clone(), targets),
    |(mut seen, mut walking, mut roots)| {
      let file = match walking.pop() {
        Some(file) => file,
        None => return Ok(Step::Halt(seen)),
      };

      match Visit::from(seen.insert(file.clone())) {
        Visit::First => {
          let Ok(found) = children(&file, &mut roots);

          walking.extend(found);
        }
        Visit::Repeated => {}
      }

      Ok(Step::Again((seen, walking, roots)))
    },
  ))
}

fn missing_sources(at: &Path) -> Result<Vec<PathBuf>, Never> {
  let Ok(reached) = compiled(at);
  let Ok(found) = console_repository::sources::LocalSources::run(
    console_repository::sources::under(&at.join("src")),
  );

  Ok(
    found
      .into_iter()
      .reject(|file| reached.contains(file))
      .collect(),
  )
}

#[test]
fn every_source_file_is_one_a_module_names() -> Result<(), Box<dyn Error>> {
  let root = LocalFiles::run(root())?;
  let crates = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(root.join("crates")),
  )?;
  let mut unnamed: Vec<String> = Vec::new();

  for at in crates.flatten().map(|entry| entry.path()) {
    let Ok(missing) = missing_sources(&at);

    unnamed.extend(missing.iter().map(|file| match file.strip_prefix(&root) {
      Ok(inside) => inside.display().to_string(),
      Err(_outside) => file.display().to_string(),
    }));
  }

  unnamed.sort();

  assert!(
    unnamed.is_empty(),
    "a file no module names is never compiled, so nothing has ever checked it: {unnamed:#?}"
  );

  Ok(())
}

#[test]
fn the_walk_finds_a_file_nothing_names() -> Result<(), Box<dyn Error>> {
  let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("every-file"),
  )?;
  prepare_modules(&here)?;
  prepare_nested_modules(&here)?;
  let Ok(missing) = missing_sources(&here);

  assert_eq!(missing, vec![here.join("src/forgotten.rs")]);

  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::remove_folder_tree(&here),
  )?;

  Ok(())
}

#[cfg(test)]
fn prepare_modules(here: &Path) -> Result<(), Box<dyn Error>> {
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(here.join("src")),
  )?;
  LocalFiles::run(whole(
    &here.join("src/lib.rs"),
    b"pub mod named;\n#[path = \"moved/away.rs\"]\nmod away;\n",
  ))?;
  LocalFiles::run(whole(&here.join("src/named.rs"), b"mod nested;\n"))?;
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(here.join("src/named")),
  )?;

  Ok(())
}

#[cfg(test)]
fn prepare_nested_modules(here: &Path) -> Result<(), Box<dyn Error>> {
  LocalFiles::run(whole(&here.join("src/named/nested.rs"), b""))?;
  console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::create_folders(here.join("src/moved")),
  )?;
  LocalFiles::run(whole(&here.join("src/moved/away.rs"), b"mod sibling;\n"))?;
  LocalFiles::run(whole(&here.join("src/moved/sibling.rs"), b""))?;
  LocalFiles::run(whole(&here.join("src/forgotten.rs"), b""))?;

  Ok(())
}

enum PrefixMatch {
  Found,
  NotFound,
}

enum DirectoryEntry {
  Directory,
  File,
}

enum Visit {
  First,
  Repeated,
}

impl From<bool> for Visit {
  fn from(inserted: bool) -> Self {
    match inserted {
      true => Self::First,
      false => Self::Repeated,
    }
  }
}

impl From<bool> for DirectoryEntry {
  fn from(directory: bool) -> Self {
    match directory {
      true => Self::Directory,
      false => Self::File,
    }
  }
}

impl ::core::convert::From<bool> for PrefixMatch {
  fn from(prefix_matches: bool) -> Self {
    match prefix_matches {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}
