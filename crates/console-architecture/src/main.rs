//! `console-architecture <facts>`: keep what the compiler saw, and draw it.
//!
//! `just map` runs this after the lint has written a file per compiled crate
//! into `<facts>`. Before a line is kept it asks cargo which libraries and
//! programs the workspace has and refuses to go on if any of them left no
//! file, because a crate the check did not reach is a crate the map would say
//! does nothing -- the one answer that looks exactly like a right one.

use console_core_atomic_writes::LocalFiles;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cargo_metadata::{Metadata, Package, TargetKind};
use console_architecture::facts::{self, LIBRARY};
#[cfg(feature = "map")]
use console_architecture::{Architecture, FACTS, MAP, PAGE};
use console_core_arguments::{
  Command, Flag, Operands, Presence, Takes, ValidationError, run_main,
};
use console_core_external_programs::Program;
use console_core_never::Never;

#[derive(Debug)]
enum MapError {
  Rootless(console_repository::NotFound),
  Cargo(std::io::Error),
  Metadata(serde_json::Error),
  FactFileName(String),
  WrongFacts(String),
  Unvisited(Vec<String>),
  HostAccess(BTreeSet<String>),
  ReadFile(PathBuf, std::io::Error),
  Facts(console_architecture::facts::Unread),
  #[cfg(not(feature = "map"))]
  MapUnavailable,
  #[cfg(feature = "map")]
  Read(console_architecture::Unread),
  #[cfg(feature = "map")]
  Elements(serde_json::Error),
  #[cfg(feature = "map")]
  Writing(console_core_atomic_writes::Unwritten),
}

impl std::fmt::Display for MapError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      MapError::Rootless(fault) => write!(to, "{fault}"),
      MapError::Cargo(fault) => write!(to, "cargo metadata: {fault}"),
      MapError::Metadata(fault) => write!(to, "could not read cargo metadata: {fault}"),
      MapError::FactFileName(name) => write!(to, "invalid filename for compiler facts: {name:?}"),
      MapError::WrongFacts(package) => write!(
        to,
        "compiler facts do not describe the expected library for {package}"
      ),
      MapError::Unvisited(missing) => write!(
        to,
        "missing compiler facts for {}. Collect fresh facts with the architecture lint in a dedicated target directory",
        missing.join(", ")
      ),
      MapError::HostAccess(found) => {
        writeln!(
          to,
          "portable packages reached host services. Pass the service in at the application boundary."
        )?;

        for access in found {
          writeln!(to, "  {access}")?;
        }

        Ok(())
      }
      MapError::ReadFile(at, fault) => write!(to, "{}: {fault}", at.display()),
      MapError::Facts(fault) => write!(to, "{fault}"),
      #[cfg(not(feature = "map"))]
      MapError::MapUnavailable => {
        write!(to, "enable the map feature to draw the architecture map")
      }
      #[cfg(feature = "map")]
      MapError::Read(fault) => write!(to, "{fault}"),
      #[cfg(feature = "map")]
      MapError::Elements(fault) => write!(
        to,
        "the page's elements would not be written as JSON: {fault}"
      ),
      #[cfg(feature = "map")]
      MapError::Writing(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for MapError {}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Built {
  package: String,
  target: String,
  crate_name: String,
}

struct FactFileName(String);

impl FactFileName {
  fn for_target(target: &Built) -> Result<Self, MapError> {
    let name = format!("{}.{}.jsonl", target.package, target.target);

    match ::core::primitive::bool::then_some(name.contains(['/', '\\', '\0']), ()) {
      ::core::option::Option::Some(()) => Err(MapError::FactFileName(name)),
      ::core::option::Option::None => Ok(Self(name)),
    }
  }
}

impl AsRef<Path> for FactFileName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn targets_of(package: &Package) -> Result<impl Iterator<Item = Built> + '_, Never> {
  Ok(package.targets.iter().filter_map(|target| {
    let name = match target.kind.first() {
      Some(
        TargetKind::Lib
        | TargetKind::RLib
        | TargetKind::DyLib
        | TargetKind::CDyLib
        | TargetKind::StaticLib
        | TargetKind::ProcMacro,
      ) => LIBRARY,
      Some(TargetKind::Bin) => target.name.as_str(),
      Some(_) | None => return None,
    };

    Some(Built {
      package: package.name.to_string(),
      target: String::from(name),
      crate_name: target.name.replace('-', "_"),
    })
  }))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsoleMetadata {
  #[serde(default)]
  portable: bool,
}

struct Workspace {
  targets: BTreeSet<Built>,
  portable: BTreeSet<String>,
}

fn expected(root: &Path) -> Result<Workspace, MapError> {
  let Ok(mut cargo) = Program::Cargo.command();
  let said = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    cargo
      .args([
        "metadata",
        "--no-deps",
        "--format-version",
        "1",
        "--offline",
      ])
      .current_dir(root),
  )
    .map_err(MapError::Cargo)?;
  let metadata: Metadata = serde_json::from_slice(&said.stdout).map_err(MapError::Metadata)?;
  let mut built = BTreeSet::new();
  let mut portable = BTreeSet::new();

  for package in &metadata.packages {
    match package.metadata.get("console") {
      Some(console) => {
        let declared: ConsoleMetadata =
          serde_json::from_value(console.clone()).map_err(MapError::Metadata)?;

        match ::core::primitive::bool::then_some(declared.portable, ()) {
          ::core::option::Option::Some(()) => {
            let _ = portable.insert(package.name.to_string());
          }
          ::core::option::Option::None => {}
        }
      }
      None => {}
    }

    let Ok(targets) = targets_of(package);

    built.extend(targets);
  }

  Ok(Workspace {
    targets: built,
    portable,
  })
}

fn gather<'a>(
  into: &Path,
  built: impl IntoIterator<Item = &'a Built>,
) -> Result<String, MapError> {
  let mut said = String::new();
  let mut missing = Vec::new();

  for one in built {
    let name = FactFileName::for_target(one)?;
    let at = into.join(name);

    match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(&at),
    ) {
      Ok(facts) => said.push_str(&facts),
      Err(fault) => {
        match fault.kind().cmp(&std::io::ErrorKind::NotFound)
        {
          ::core::cmp::Ordering::Equal => {
            missing.push(format!("{} ({})", one.package, one.target))
          }
          ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(MapError::ReadFile(at, fault)),
        }
      }
    }
  }

  match missing.len() {
    0 => Ok(said),
    1.. => Err(MapError::Unvisited(missing)),
  }
}

fn portable_facts(into: &Path, workspace: &Workspace) -> Result<Vec<facts::Fact>, MapError> {
  let libraries: BTreeMap<&str, &Built> = workspace
    .targets
    .iter()
    .filter(|built| built.target == LIBRARY)
    .map(|built| (built.crate_name.as_str(), built))
    .collect();
  let mut visited: BTreeSet<&Built> = libraries
    .values()
    .copied()
    .filter(|built| workspace.portable.contains(&built.package))
    .collect();
  let mut pending: VecDeque<&Built> = visited.iter().copied().collect();
  let mut collected = Vec::new();

  for _ in libraries.keys() {
    let built = match pending.pop_front() {
      Some(built) => built,
      None => break,
    };
    let said = gather(into, [built])?;
    let mut known = facts::read(&said).map_err(MapError::Facts)?;
    let own_build = known.iter().any(|fact| {
      fact.kind == facts::Kind::Builds
        && fact.package == built.package
        && fact.target == built.target
        && fact.what == built.crate_name
    });

    match own_build.then_some(()) {
      Some(()) => {}
      None => return Err(MapError::WrongFacts(built.package.clone())),
    }

    let dependencies = known
      .iter()
      .filter(|fact| matches!(fact.kind, facts::Kind::Links | facts::Kind::DirectLink))
      .filter_map(|fact| libraries.get(fact.what.as_str()).copied());

    for dependency in dependencies {
      match visited.insert(dependency).then_some(()) {
        Some(()) => pending.push_back(dependency),
        None => {}
      }
    }

    collected.append(&mut known);
  }

  Ok(collected)
}

fn checked_facts(
  root: &Path,
  into: &Path,
  check: Presence,
) -> Result<Vec<facts::Fact>, MapError> {
  let workspace = expected(root)?;

  match check {
    Presence::Present => {}
    Presence::Absent => {
      let said = gather(into, &workspace.targets)?;

      return facts::read(&said).map_err(MapError::Facts);
    }
  }

  let collected = portable_facts(into, &workspace)?;
  let Ok(violations) = facts::portable_violations(&collected, &workspace.portable);

  match violations.len() {
    0 => Ok(collected),
    1.. => Err(MapError::HostAccess(violations)),
  }
}

#[cfg(feature = "map")]
fn draw_map(root: &Path, collected: Vec<facts::Fact>) -> Result<(), MapError> {
  let Ok(facts_2) = facts::pruned(collected);
  let Ok(written) = facts::serialize(&facts_2);

  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(FACTS),
    written.as_bytes(),
  ))
  .map_err(MapError::Writing)?;

  let architecture = Architecture::read(root).map_err(MapError::Read)?;
  let Ok(map) = architecture.render();
  let page = architecture.page().map_err(MapError::Elements)?;

  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(MAP),
    map.as_bytes(),
  ))
  .map_err(MapError::Writing)?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(PAGE),
    page.as_bytes(),
  ))
  .map_err(MapError::Writing)
}

#[cfg(not(feature = "map"))]
fn draw_map(_root: &Path, _collected: Vec<facts::Fact>) -> Result<(), MapError> {
  Err(MapError::MapUnavailable)
}

const FACTS_AT: [&str; 1] = ["FACTS"];

const CHECK_PORTABLE: Flag = Flag {
  spelling: "--check-portable",
  takes: Takes::None,
  about: "check portable libraries against freshly collected facts",
};

const COMMAND: Command = Command {
  name: "console-architecture",
  about: "keep what the compiler saw in FACTS, and draw the map of it",
  flags: &[CHECK_PORTABLE],
  operands: Operands::Named(&FACTS_AT),
};

fn facts(said: &[String]) -> Result<(PathBuf, Presence), ValidationError> {
  let line = console_core_arguments::read(&COMMAND, said)?;
  let [into] = line.exactly(FACTS_AT)?;
  let Ok(check) = line.presence(CHECK_PORTABLE);

  Ok((PathBuf::from(into), check))
}

fn run((into, check): (PathBuf, Presence)) -> Result<(), MapError> {
  let root = console_repository::LocalFiles::run(console_repository::root())
    .map_err(MapError::Rootless)?;
  let collected = checked_facts(&root, &into, check)?;

  match check {
    Presence::Present => Ok(()),
    Presence::Absent => draw_map(&root, collected),
  }
}

fn main() -> ExitCode {
  let said: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = run_main(&COMMAND, &said, facts, run);

  code
}
