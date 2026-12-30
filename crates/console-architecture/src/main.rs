//! `console-architecture <facts>`: keep what the compiler saw, and draw it.
//!
//! `just map` runs this after the lint has written a file per compiled crate
//! into `<facts>`. Before a line is kept it asks cargo which libraries and
//! programs the workspace has and refuses to go on if any of them left no
//! file, because a crate the check did not reach is a crate the map would say
//! does nothing -- the one answer that looks exactly like a right one.

use console_core_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cargo_metadata::{Metadata, Package, TargetKind};
use console_architecture::ConsoleMetadata;
#[cfg(any(feature = "security", feature = "map"))]
use console_architecture::FACTS;
use console_architecture::facts::{self, LIBRARY};
#[cfg(feature = "map")]
use console_architecture::{Architecture, MAP, PAGE, operating_system};
use console_core_arguments::{
  Command, Flag, Operands, Presence, Reason, Takes, ValidationError, run_main,
};
use console_core_external_programs::Program;
use console_core_never::Never;

#[cfg(any(feature = "security", feature = "map"))]
mod security;

#[derive(Debug)]
enum MapError {
  Rootless(console_repository::NotFound),
  Cargo(std::io::Error),
  Metadata(serde_json::Error),
  Input(InputError),
  Output(OutputError),
  #[cfg(any(feature = "security", feature = "map"))]
  Contract(security::Failure),
}

#[derive(Debug)]
enum InputError {
  FactFileName(String),
  WrongFacts(String),
  Unvisited(Vec<String>),
  Access(BTreeSet<String>),
  Source(SourceError),
}

#[derive(Debug)]
enum SourceError {
  ReadFile(PathBuf, std::io::Error),
  Facts(console_architecture::facts::Unread),
}

#[derive(Debug)]
enum OutputError {
  #[cfg(not(feature = "map"))]
  MapUnavailable,
  #[cfg(feature = "map")]
  Read(console_architecture::Unread),
  #[cfg(feature = "map")]
  Elements(serde_json::Error),
  #[cfg(feature = "map")]
  OperatingSystem(operating_system::MissingCrate),
  #[cfg(any(feature = "security", feature = "map"))]
  Writing(console_core_atomic_writes::Unwritten),
}

impl std::fmt::Display for MapError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      MapError::Rootless(fault) => write!(to, "{fault}"),
      MapError::Cargo(fault) => write!(to, "cargo metadata: {fault}"),
      MapError::Metadata(fault) => write!(to, "could not read cargo metadata: {fault}"),
      MapError::Input(error) => error.fmt(to),
      MapError::Output(error) => error.fmt(to),
      #[cfg(any(feature = "security", feature = "map"))]
      MapError::Contract(error) => error.fmt(to),
    }
  }
}

impl std::fmt::Display for InputError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::FactFileName(name) => write!(to, "invalid filename for compiler facts: {name:?}"),
      Self::WrongFacts(package) => write!(
        to,
        "compiler facts do not describe the expected library for {package}"
      ),
      Self::Unvisited(missing) => write!(
        to,
        "missing compiler facts for {}. Collect fresh facts with the architecture lint in a dedicated target directory",
        missing.join(", ")
      ),
      Self::Access(found) => write_host_access(found, to),
      Self::Source(error) => error.fmt(to),
    }
  }
}

impl std::fmt::Display for SourceError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::ReadFile(at, fault) => write!(to, "{}: {fault}", at.display()),
      Self::Facts(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::fmt::Display for OutputError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      #[cfg(not(feature = "map"))]
      Self::MapUnavailable => write!(to, "enable the map feature to draw the architecture map"),
      #[cfg(feature = "map")]
      Self::Read(fault) => write!(to, "{fault}"),
      #[cfg(feature = "map")]
      Self::Elements(fault) => write!(
        to,
        "the page's elements would not be written as JSON: {fault}"
      ),
      #[cfg(feature = "map")]
      Self::OperatingSystem(fault) => write!(to, "{fault}"),
      #[cfg(any(feature = "security", feature = "map"))]
      Self::Writing(fault) => write!(to, "{fault}"),
    }
  }
}

fn write_host_access(
  found: &BTreeSet<String>,
  to: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
  writeln!(
    to,
    "portable packages reached host services. Pass the service in at the application boundary."
  )?;

  for access in found {
    writeln!(to, "  {access}")?;
  }

  Ok(())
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

    name.find(['/', '\\', '\0']).map_or(Ok(()), |_| {
      Err(MapError::Input(InputError::FactFileName(name.clone())))
    })?;
    Ok(Self(name))
  }
}

impl AsRef<Path> for FactFileName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn targets_of(package: &Package) -> Result<impl Iterator<Item = Built> + '_, Never> {
  Ok(package.targets.iter().flat_map(|target| {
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

struct Workspace {
  targets: BTreeSet<Built>,
  portable: BTreeSet<String>,
}

fn workspace_metadata(root: &Path) -> Result<Metadata, MapError> {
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
  serde_json::from_slice(&said.stdout).map_err(MapError::Metadata)
}

fn expected(root: &Path) -> Result<Workspace, MapError> {
  let metadata = workspace_metadata(root)?;
  let mut built = BTreeSet::new();
  let mut portable = BTreeSet::new();

  for package in &metadata.packages {
    note_package(package, &mut built, &mut portable)?;
  }

  Ok(Workspace {
    targets: built,
    portable,
  })
}

fn note_package(
  package: &Package,
  built: &mut BTreeSet<Built>,
  portable: &mut BTreeSet<String>,
) -> Result<(), MapError> {
  let declared = ConsoleMetadata::read(package.name.as_str(), &package.metadata)
    .map_err(MapError::Metadata)?;
  portable.extend(declared.portable.then(|| package.name.to_string()));

  let Ok(targets) = targets_of(package);

  built.extend(targets);

  Ok(())
}

fn gather<'a>(
  into: &Path,
  built: impl IntoIterator<Item = &'a Built>,
) -> Result<String, MapError> {
  let mut said = String::new();
  let mut missing = Vec::new();

  for one in built {
    gather_one(into, one, &mut said, &mut missing)?;
  }

  match missing.len() {
    0 => Ok(said),
    1.. => Err(MapError::Input(InputError::Unvisited(missing))),
  }
}

fn gather_one(
  into: &Path,
  one: &Built,
  said: &mut String,
  missing: &mut Vec<String>,
) -> Result<(), MapError> {
  let name = FactFileName::for_target(one)?;
  let at = into.join(name);

  match LocalFiles::run(console_core_atomic_writes::filesystem::read_text(&at)) {
    Ok(facts) => {
      said.push_str(&facts);

      Ok(())
    }
    Err(fault) => missing_or_read(one, at, fault, missing),
  }
}

fn missing_or_read(
  one: &Built,
  at: PathBuf,
  fault: std::io::Error,
  missing: &mut Vec<String>,
) -> Result<(), MapError> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => {
      missing.push(format!("{} ({})", one.package, one.target));

      Ok(())
    }
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(MapError::Input(
      InputError::Source(SourceError::ReadFile(at, fault)),
    )),
  }
}

fn portable_facts(into: &Path, workspace: &Workspace) -> Result<Vec<facts::Fact>, MapError> {
  let libraries: BTreeMap<&str, &Built> = workspace
    .targets
    .iter()
    .reject(|built| built.target != LIBRARY)
    .map(|built| (built.crate_name.as_str(), built))
    .collect();
  let mut visited: BTreeSet<&Built> = libraries
    .values()
    .copied()
    .reject(|built| !workspace.portable.contains(&built.package))
    .collect();
  let mut pending: VecDeque<&Built> = visited.iter().copied().collect();
  let mut collected = Vec::new();

  for _ in libraries.keys() {
    let step = next_built(&mut pending)?;

    match step {
      Visit::Done => break,
      Visit::One(built) => {
        let mut walk = PortableWalk {
          into,
          libraries: &libraries,
          visited: &mut visited,
          pending: &mut pending,
          collected: &mut collected,
        };
        visit_built(&mut walk, built)?;
      }
    }
  }

  Ok(collected)
}

enum Visit<'a> {
  Done,
  One(&'a Built),
}

fn next_built<'a>(pending: &mut VecDeque<&'a Built>) -> Result<Visit<'a>, MapError> {
  Ok(match pending.pop_front() {
    Some(built) => Visit::One(built),
    None => Visit::Done,
  })
}

struct PortableWalk<'a, 'b> {
  into: &'b Path,
  libraries: &'b BTreeMap<&'b str, &'a Built>,
  visited: &'b mut BTreeSet<&'a Built>,
  pending: &'b mut VecDeque<&'a Built>,
  collected: &'b mut Vec<facts::Fact>,
}

fn visit_built<'a>(walk: &mut PortableWalk<'a, '_>, built: &'a Built) -> Result<(), MapError> {
  let said = gather(walk.into, [built])?;
  let mut known = facts::read(&said)
    .map_err(|error| MapError::Input(InputError::Source(SourceError::Facts(error))))?;
  verify_build(&known, built)?;

  let Ok(()) = queue_dependencies(&known, walk.libraries, walk.visited, walk.pending);

  walk.collected.append(&mut known);

  Ok(())
}

fn verify_build(known: &[facts::Fact], built: &Built) -> Result<(), MapError> {
  known
    .iter()
    .find(|fact| {
      (&fact.kind, &fact.package, &fact.target, &fact.what)
        == (
          &facts::Kind::Builds,
          &built.package,
          &built.target,
          &built.crate_name,
        )
    })
    .map(|_| ())
    .ok_or_else(|| MapError::Input(InputError::WrongFacts(built.package.clone())))
}

fn queue_dependencies<'a>(
  known: &[facts::Fact],
  libraries: &BTreeMap<&str, &'a Built>,
  visited: &mut BTreeSet<&'a Built>,
  pending: &mut VecDeque<&'a Built>,
) -> Result<(), Never> {
  let dependencies = known
    .iter()
    .reject(|fact| !matches!(fact.kind, facts::Kind::Links | facts::Kind::DirectLink))
    .flat_map(|fact| libraries.get(fact.what.as_str()).copied());

  for dependency in dependencies {
    pending.extend(visited.insert(dependency).then_some(dependency));
  }

  Ok(())
}

fn checked_facts(
  root: &Path,
  into: &Path,
  check: Presence,
) -> Result<Vec<facts::Fact>, MapError> {
  let workspace = expected(root)?;

  match check {
    Presence::Present => checked_portable(into, &workspace),
    Presence::Absent => checked_all(into, &workspace),
  }
}

fn checked_all(into: &Path, workspace: &Workspace) -> Result<Vec<facts::Fact>, MapError> {
  let said = gather(into, &workspace.targets)?;

  facts::read(&said)
    .map_err(|error| MapError::Input(InputError::Source(SourceError::Facts(error))))
}

fn checked_portable(into: &Path, workspace: &Workspace) -> Result<Vec<facts::Fact>, MapError> {
  let collected = portable_facts(into, &workspace)?;
  let Ok(violations) = facts::portable_violations(&collected, &workspace.portable);

  match violations.len() {
    0 => Ok(collected),
    1.. => Err(MapError::Input(InputError::Access(violations))),
  }
}

#[cfg(feature = "map")]
fn draw_map(root: &Path, collected: Vec<facts::Fact>) -> Result<(), MapError> {
  draw_operating_system(root)?;

  let Ok(facts_2) = facts::pruned(collected);
  security::write(root, &facts_2)?;
  let Ok(written) = facts::serialize(&facts_2);

  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(FACTS),
    written.as_bytes(),
  ))
  .map_err(|error| MapError::Output(OutputError::Writing(error)))?;

  let architecture =
    Architecture::read(root).map_err(|error| MapError::Output(OutputError::Read(error)))?;
  let Ok(map) = architecture.render();
  let page = architecture
    .page()
    .map_err(|error| MapError::Output(OutputError::Elements(error)))?;

  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(MAP),
    map.as_bytes(),
  ))
  .map_err(|error| MapError::Output(OutputError::Writing(error)))?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(PAGE),
    page.as_bytes(),
  ))
  .map_err(|error| MapError::Output(OutputError::Writing(error)))
}

#[cfg(not(feature = "map"))]
fn draw_map(_root: &Path, _collected: Vec<facts::Fact>) -> Result<(), MapError> {
  Err(MapError::Output(OutputError::MapUnavailable))
}

#[cfg(feature = "map")]
fn draw_operating_system(root: &Path) -> Result<(), MapError> {
  let metadata = workspace_metadata(root)?;
  let document = operating_system::render(&metadata)
    .map_err(|error| MapError::Output(OutputError::OperatingSystem(error)))?;

  LocalFiles::run(console_core_atomic_writes::whole(
    &root.join(operating_system::PATH),
    document.as_bytes(),
  ))
  .map_err(|error| MapError::Output(OutputError::Writing(error)))
}

#[cfg(not(feature = "map"))]
fn draw_operating_system(_root: &Path) -> Result<(), MapError> {
  Err(MapError::Output(OutputError::MapUnavailable))
}

const FACTS_AT: [&str; 1] = ["FACTS"];

const CHECK_PORTABLE: Flag = Flag {
  spelling: "--check-portable",
  takes: Takes::None,
  about: "check portable libraries against freshly collected facts",
};

const OPERATING_SYSTEM: Flag = Flag {
  spelling: "--operating-system",
  takes: Takes::None,
  about: "regenerate the operating-system diagrams from the workspace",
};

const SECURITY: Flag = Flag {
  spelling: "--security-review",
  takes: Takes::None,
  about: "review target boundaries from saved facts or a fresh FACTS directory",
};

const COMMAND: Command = Command {
  name: "console-architecture",
  about: "draw the desktop and operating-system architecture maps",
  flags: &[CHECK_PORTABLE, OPERATING_SYSTEM, SECURITY],
  operands: Operands::Optional("FACTS"),
};

enum Request {
  Desktop { facts: PathBuf, check: Presence },
  OperatingSystem,
  Security(Option<PathBuf>),
}

fn request(said: &[String]) -> Result<Request, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, said)?;
  let Ok(check) = line.presence(CHECK_PORTABLE);
  let Ok(operating_system) = line.presence(OPERATING_SYSTEM);
  let Ok(security) = line.presence(SECURITY);

  match (security, operating_system, check) {
    (Presence::Present, _, _) => security_request(&line, operating_system, check),
    (Presence::Absent, Presence::Present, Presence::Absent) => operating_request(&line),
    (Presence::Absent, Presence::Present, Presence::Present) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(CHECK_PORTABLE.spelling.to_string()));
      Err(refusal)
    }
    (Presence::Absent, Presence::Absent, desktop_check) => desktop_request(&line, desktop_check),
  }
}

fn security_request(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  operating_system: Presence,
  check: Presence,
) -> Result<Request, ValidationError> {
  match (operating_system, check) {
    (Presence::Absent, Presence::Absent) => {
      let Ok(operands) = line.operands();
      Ok(Request::Security(operands.first().map(PathBuf::from)))
    }
    (Presence::Present, _) | (Presence::Absent, Presence::Present) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(SECURITY.spelling.to_string()));
      Err(refusal)
    }
  }
}

fn operating_request(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<Request, ValidationError> {
  let [] = line.exactly([])?;

  Ok(Request::OperatingSystem)
}

fn desktop_request(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  check: Presence,
) -> Result<Request, ValidationError> {
  let [into] = line.exactly(FACTS_AT)?;

  Ok(Request::Desktop {
    facts: PathBuf::from(into),
    check,
  })
}

fn run(request: Request) -> Result<(), MapError> {
  let root = console_repository::LocalFiles::run(console_repository::root())
    .map_err(MapError::Rootless)?;

  match request {
    Request::OperatingSystem => draw_operating_system(&root),
    #[cfg(any(feature = "security", feature = "map"))]
    Request::Security(directory) => security::review(&root, directory.as_deref()),
    #[cfg(not(any(feature = "security", feature = "map")))]
    Request::Security(_directory) => Err(MapError::Output(OutputError::MapUnavailable)),
    Request::Desktop { facts, check } => run_desktop(&root, &facts, check),
  }
}

fn run_desktop(root: &Path, facts: &Path, check: Presence) -> Result<(), MapError> {
  let collected = checked_facts(root, facts, check)?;

  match check {
    Presence::Present => Ok(()),
    Presence::Absent => draw_map(root, collected),
  }
}

fn main() -> ExitCode {
  let said: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = run_main(&COMMAND, &said, request, run);

  code
}
