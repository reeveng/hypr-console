//! What a family of crates is allowed to depend on, held against every
//! manifest in the tree.
//!
//! `console-core-*` is the bottom of this workspace: arithmetic, types, and the
//! one or two places that ask the machine a question nothing else can answer
//! for them. Everything else may reach down into it and it reaches down into
//! nothing, which is what makes a core crate a thing another crate can take
//! without taking the desktop with it.
//!
//! Nothing was enforcing that. It was true, and it was true the way a rule kept
//! by memory is true -- the former reconnect worker started a thread, and a sweep
//! for EXPLICIT035 nearly gave it a dependency on `console-program-lifetime`
//! before anyone noticed which family it was in. A dependency added in a hurry
//! is exactly how a layer goes, and nothing about it looks wrong in the diff it
//! arrives in.
//!
//! `cargo dylint` cannot ask this. A lint sees one crate being compiled and the
//! names it spells, not the shape of the tree above it, so the question of who
//! may depend on whom is asked here where every manifest can be read at once.
//!
//! The last two are about the name rather than the dependency and are here for
//! the same reason: a name is a question about the whole tree. What they deny is
//! what the crate rule already says out loud -- a crate that would be a shelf
//! does not get created, and a word that names the mechanism is a word the name
//! does not need -- denied by the ratchet the rest of the workspace uses, which
//! is that a rule is written the day the last name breaking it is gone.
//! `engine` and `controller` are off both lists deliberately rather than by
//! oversight: `console-manifest-engine` is the thing that applies and
//! `console-input-controller` is the pad someone holds, and neither word is
//! standing in for what its crate does.
//!
//! The third question is what a core crate may reach for rather than what it
//! may depend on. `console-core-*` is described as arithmetic and types with no
//! machine in them, and five of them name one: the file writer EXPLICIT040
//! points at, the two crates that are the only holders of a `Command`, the
//! place `HOME` is read once, and the place the locale variables are. Each of
//! those is the crate that owns that question, which is the whole reason the
//! other crates do not have to ask it -- so the rule is not that a core crate
//! reaches nothing, it is that reaching is a thing someone wrote down. The
//! list below is that writing, and a sixth core crate reaching for the
//! filesystem, the environment or a process is red until it is either an edge
//! on this list or not a core crate.
//!
//! Whether a name is idiomatic and describes its job in a few words still
//! takes a human reading. The walk that asks those questions is beside the
//! crate rule itself.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use console_repository::{LocalFiles, RelativePath, root};

const FAMILY: &str = "console-core-";

const TEST_PROVIDERS: &[(&str, &str)] = &[
  (
    "console-core-atomic-writes",
    "console-application-calculator-configuration",
  ),
  ("console-core-atomic-writes", "console-program-runtime"),
  ("console-core-font-configuration", "console-waiting"),
  ("console-core-integer-sets", "console-waiting"),
  (
    "console-core-video-decoding-advanced-video-coding",
    "console-waiting",
  ),
  (
    "console-core-video-decoding-aomedia-video-1",
    "console-waiting",
  ),
  (
    "console-core-video-decoding-aomedia-video-1",
    "console-program-lifetime",
  ),
];

const HOST_PROVIDERS: &[(&str, &str)] = &[
  ("console-core-effect", "console-program-lifetime"),
  ("console-core-effect", "console-waiting"),
  ("console-core-tracing", "console-waiting"),
  (
    "console-core-external-programs",
    "console-operating-system-files-local",
  ),
  (
    "console-core-internal-programs",
    "console-operating-system-files-local",
  ),
  ("console-core-font-database", "console-concurrency"),
  (
    "console-core-video-decoding-aomedia-video-1",
    "console-concurrency",
  ),
  (
    "console-core-atomic-writes",
    "console-operating-system-atomic-writes",
  ),
  (
    "console-core-byte-sources",
    "console-operating-system-files-local",
  ),
  (
    "console-core-byte-streams",
    "console-operating-system-files-local",
  ),
  (
    "console-core-font-database",
    "console-operating-system-files-local",
  ),
  (
    "console-core-logging",
    "console-operating-system-error-reporting",
  ),
  (
    "console-core-processes",
    "console-operating-system-processes",
  ),
  (
    "console-core-randomness",
    "console-operating-system-randomness",
  ),
  (
    "console-core-temporary-directories",
    "console-operating-system-files-local",
  ),
  ("console-core-text-layout", "console-operating-system-fonts"),
  (
    "console-core-video-decoding-aomedia-video-1",
    "console-operating-system-error-numbers",
  ),
];

fn manifests() -> Result<BTreeMap<String, String>, Box<dyn Error>> {
  let mut held = BTreeMap::new();
  let root = LocalFiles::run(root())?;
  let crates = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(root.join("crates")),
  )?;

  for at in crates.flatten().map(|entry| entry.path()) {
    let manifest = at.join("Cargo.toml");
    let named = match at.file_name().and_then(|named| named.to_str()) {
      Some(named) => named.to_string(),
      None => continue,
    };

    let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&manifest),
    ) {
      Ok(said) => said,
      Err(_nothing_there) => continue,
    };

    held.insert(named, said);
  }

  Ok(held)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DependencyKind {
  Library,
  Test,
}

fn depends_on(said: &str) -> Result<Vec<(DependencyKind, String)>, Never> {
  let mut found = Vec::new();
  let mut section = None;

  for line in said.lines().map(str::trim) {
    match line
      .strip_prefix('[')
      .and_then(|header| header.strip_suffix(']'))
    {
      Some(header) => {
        let Ok((package, kind)) = depends_on_for_header(header);

        let Ok(()) = depends_on_on_header(&mut found, &mut section, package, kind);
      }
      None => match (section, line.split_once('=')) {
        (Some(category), Some((key, _))) => {
          let Ok(name) = depends_on_for_key(key);

          found.push((category, name.to_owned()));
        }
        _ => {}
      },
    }
  }

  found.retain(|(_, name)| name.starts_with("console-"));
  Ok(found)
}

fn depends_on_for_header(header: &str) -> Result<(Option<&str>, Option<DependencyKind>), Never> {
  let (table, package) = match header.split_once('.') {
    Some((table, package)) => (table, Some(package)),
    None => (header, None),
  };
  let kind = match table {
    "dependencies" => Some(DependencyKind::Library),
    "dev-dependencies" => Some(DependencyKind::Test),
    _ => None,
  };
  Ok((package, kind))
}

fn depends_on_on_header(
  found: &mut Vec<(DependencyKind, String)>,
  section: &mut Option<DependencyKind>,
  package: Option<&str>,
  kind: Option<DependencyKind>,
) -> Result<(), Never> {
  *section = match (kind, package) {
    (Some(kind_of_dependency), Some(name)) => {
      found.push((kind_of_dependency, name.to_owned()));
      None
    }
    (scope, None) => scope,
    (None, Some(_)) => None,
  };
  Ok(())
}

fn depends_on_for_key(key: &str) -> Result<&str, Never> {
  Ok(match key.split_once('.') {
    Some((name, _)) => name,
    None => key.trim(),
  })
}

#[test]
fn dependency_tables_keep_their_scope() {
  let Ok(found) = depends_on(
    "[dev-dependencies.console-sample]\nworkspace = true\n[dependencies]\nconsole-sample.workspace = true\n",
  );

  assert_eq!(
    found,
    [
      (DependencyKind::Test, String::from("console-sample")),
      (DependencyKind::Library, String::from("console-sample")),
    ]
  );
}

#[test]
fn a_core_crate_depends_on_nothing_but_the_core() -> Result<(), Box<dyn Error>> {
  let held = manifests()?;

  let reaching: Vec<String> = held
    .iter()
    .reject(|(named, _)| !named.starts_with(FAMILY))
    .flat_map(|(named, said)| {
      let Ok(on) = depends_on(said);

      on.into_iter()
        .reject(move |(kind, dependency)| {
          let file_transactions = match (named.as_str(), kind, dependency.as_str()) {
 ("console-core-directory-listing" | "console-core-places", DependencyKind::Library, "console-operating-system-files-local") => said.contains("console-operating-system-files-local = { workspace = true, features = [\"transactions\"] }"),
 _ => false,
};
          let Ok(compute) = hosted_compute(named);
          let hosted = match (dependency.as_str(), compute) {
 ("console-operating-system", Some((feature,edge))) => [feature,edge].into_iter().all(|needle| said.contains(needle)),
 _ => false,
};
          let media_types = match (dependency.as_str(), named.as_str()) {
 ("console-content-types", "console-core-audio-decoding-metadata" | "console-core-electronic-publication-files" | "console-core-uniform-resource-locators") => {
   let inline = said.lines().flat_map(|line| line.strip_prefix("console-content-types = ")).any(|line| line.contains("default-features = false"));
   let table = said.contains("[dependencies.console-content-types]\npath = \"../console-content-types\"\ndefault-features = false");
   (inline,table) != (false,false)
 }
 _ => false,
};
          let test_provider = matches!((kind, TEST_PROVIDERS.contains(&(named.as_str(), dependency.as_str()))), (DependencyKind::Test,true));

          [dependency.starts_with(FAMILY), test_provider, file_transactions, hosted, media_types, HOST_PROVIDERS.contains(&(named.as_str(), dependency.as_str()))].into_iter().any(core::convert::identity)
        })
        .map(move |(_, target)| format!("{named} -> {target}"))
    })
    .collect();

  assert!(
    reaching.is_empty(),
    "a core crate is the bottom of the tree and reaches down into nothing: {reaching:?}"
  );

  Ok(())
}

fn hosted_compute(named: &str) -> Result<Option<(&'static str, &'static str)>, Never> {
  const HOSTED: [(&str, &str, &str); 2] = [
    (
      "console-core-font-reading",
      r#"hosted-compute = ["std", "dep:console-operating-system"]"#,
      "console-operating-system = { workspace = true, optional = true }",
    ),
    (
      "console-core-scalable-vector-graphics-rasterizer",
      r#"hosted-compute = ["dep:console-operating-system"]"#,
      "[dependencies.console-operating-system]\nworkspace = true\noptional = true",
    ),
  ];
  Ok(
    HOSTED
      .iter()
      .find(|(host, _, _)| named == *host)
      .map(|(_, feature, edge)| (*feature, *edge)),
  )
}

#[test]
fn every_crate_in_the_tree_says_what_family_it_is_in() -> Result<(), Box<dyn Error>> {
  let held = manifests()?;
  let strange: Vec<&String> = held
    .keys()
    .reject(|named| named.starts_with("console-"))
    .collect();

  assert!(
    strange.is_empty(),
    "every crate here is a console-*: {strange:?}"
  );

  Ok(())
}

const SHELVES: [&str; 15] = [
  "base", "common", "data", "extras", "helper", "helpers", "info", "lib", "misc", "shared",
  "stuff", "support", "things", "util", "utils",
];

const MECHANISMS: [&str; 18] = [
  "adapter",
  "backend",
  "broker",
  "claim",
  "daemon",
  "dispatcher",
  "factory",
  "handler",
  "host",
  "manager",
  "mgr",
  "module",
  "modules",
  "provider",
  "registry",
  "service",
  "services",
  "wrapper",
];

fn named_with(denied: &[&str]) -> Result<Vec<String>, Box<dyn Error>> {
  let held = manifests()?;
  let denied_2: BTreeSet<&str> = denied.iter().copied().collect();

  let named = held
    .keys()
    .flat_map(|named| {
      named
        .split('-')
        .reject(|word| !denied_2.contains(*word))
        .reject(|word| (*word, named.ends_with("-service")) == ("service", true))
        .reject(|word| {
          matches!(
            (named.as_str(), *word),
            (
              "console-core-audio-decoding-base-media-container"
                | "console-core-video-decoding-base-media-container"
                | "console-core-base-media-boxes",
              "base"
            ) | (
              "console-core-single-instruction-multiple-data"
                | "console-core-single-instruction-multiple-data-aarch64"
                | "console-core-single-instruction-multiple-data-x86",
              "data"
            )
          )
        })
        .map(|word| format!("{named}, for {word}"))
        .collect::<Vec<String>>()
    })
    .collect();

  Ok(named)
}

#[test]
fn nothing_here_is_a_shelf() -> Result<(), Box<dyn Error>> {
  let shelved = named_with(&SHELVES)?;

  assert!(
    shelved.is_empty(),
    "a crate that would be a shelf does not get created, it gets a job: {shelved:?}"
  );

  Ok(())
}

#[test]
fn no_crate_is_named_for_the_mechanism_it_happens_to_be() -> Result<(), Box<dyn Error>> {
  let names = named_with(&MECHANISMS)?;
  let mechanical: Vec<_> = names
    .into_iter()
    .reject(|name| {
      matches!(
        name.as_str(),
        "console-application-task-manager, for manager"
          | "console-package-manager, for manager"
          | "console-package-manager-flatpak, for manager"
          | "console-package-manager-mise, for manager"
          | "console-package-manager-nix, for manager"
          | "console-package-manager-pacman, for manager"
      )
    })
    .collect();

  assert!(
    mechanical.is_empty(),
    "a word that names the mechanism is a word the name does not need: {mechanical:?}"
  );

  Ok(())
}

const MACHINE: [&str; 3] = ["std::fs", "std::env", "std::process"];

const EDGES: [(&str, &str); 19] = [
  (
    "console-core-filesystem-contract",
    "the nonblocking file provider returns an open file",
  ),
  (
    "console-core-interprocess-communication",
    "sealed shared memory is passed as a file descriptor",
  ),
  (
    "console-core-video-decoding-aomedia-video-1",
    "decoder tests read fixture paths and expected hashes from the environment",
  ),
  (
    "console-core-byte-streams",
    "file-backed buffered sources report their length and seekability here",
  ),
  (
    "console-core-byte-sources",
    "positioned file reads and length queries shared by format readers",
  ),
  (
    "console-core-arguments",
    "a program's edge, where its words come in and its exit code goes out, written once",
  ),
  (
    "console-core-external-programs",
    "the one list of programs this desktop did not write",
  ),
  (
    "console-core-internal-programs",
    "the other list, and where a staged binary is found",
  ),
  (
    "console-core-places",
    "where `HOME` is read, once, for the whole tree",
  ),
  (
    "console-core-localization",
    "where the locale variables are read, once",
  ),
  (
    "console-core-temporary-directories",
    "an empty directory of this process's own, made once",
  ),
  (
    "console-core-font-configuration",
    "font configuration files are read from the filesystem",
  ),
  (
    "console-core-font-database",
    "font files are read from the filesystem and environment variables locate them",
  ),
  (
    "console-core-font-reading",
    "font files are opened from the filesystem",
  ),
  (
    "console-core-joint-photographic-experts-group-2000-files",
    "jpeg 2000 files are read from the filesystem",
  ),
  (
    "console-core-portable-document-syntax",
    "PDF objects are read from files",
  ),
  (
    "console-core-portable-document-text",
    "locale variables are read from the environment",
  ),
  (
    "console-core-video-decoding-advanced-video-coding",
    "H.264 bitstreams are read from files",
  ),
  (
    "console-core-video-decoding-high-efficiency-video-coding",
    "HEVC bitstreams are read from files",
  ),
];

fn crate_sources(root: &Path, name: &str) -> Result<Vec<PathBuf>, Never> {
  match RelativePath::new(Path::new(name)) {
    Ok(relative) => console_repository::sources::LocalSources::run(
      console_repository::sources::under(&root.join("crates").join(relative).join("src")),
    ),
    Err(_invalid_crate_path) => Ok(Vec::new()),
  }
}

#[test]
fn a_core_crate_reaches_the_machine_only_where_it_is_the_edge() -> Result<(), Box<dyn Error>> {
  let allowed: BTreeSet<&str> = EDGES.iter().map(|(named, _why)| *named).collect();
  let held = manifests()?;
  let root = LocalFiles::run(root())?;

  let reaching: Vec<String> = held
    .keys()
    .reject(|named| !named.starts_with(FAMILY))
    .reject(|named| allowed.contains(&named.as_str()))
    .flat_map(|named| {
      let Ok(files) = crate_sources(&root, named);

      files
        .into_iter()
        .flat_map(|at| {
          match console_core_atomic_writes::LocalFiles::run(
            console_core_atomic_writes::filesystem::read_text(&at),
          ) {
            Ok(said) => Some((at, said)),
            Err(_unreadable_is_not_reaching) => None,
          }
        })
        .flat_map(move |(at, said)| {
          MACHINE
            .iter()
            .reject(|reach| !said.contains(*reach))
            .map(|reach| format!("{named} names {reach} in {}", at.display()))
            .collect::<Vec<String>>()
        })
    })
    .collect();

  assert!(
    reaching.is_empty(),
    "a core crate is arithmetic, and the machine is asked by the crate that owns the question: {reaching:?}"
  );

  Ok(())
}

#[test]
fn every_edge_named_here_is_still_a_core_crate_that_reaches() -> Result<(), Box<dyn Error>> {
  let held = manifests()?;
  let root = LocalFiles::run(root())?;

  let stale: Vec<String> = EDGES
    .iter()
    .reject(|(named, _why)| {
      let gone = !held.contains_key(*named);

      let Ok(files) = crate_sources(&root, named);
      let quiet = files
        .into_iter()
        .flat_map(|at| {
          match console_core_atomic_writes::LocalFiles::run(
            console_core_atomic_writes::filesystem::read_text(at),
          ) {
            Ok(said) => Some(said),
            Err(_unreadable_is_quiet) => None,
          }
        })
        .all(|said| MACHINE.iter().all(|reach| !said.contains(reach)));

      (gone, quiet) == (false, false)
    })
    .map(|(named, why)| format!("{named}, {why}"))
    .collect();

  assert!(
    stale.is_empty(),
    "an edge that no longer reaches is a line to delete rather than a permission to keep: {stale:?}"
  );

  Ok(())
}
