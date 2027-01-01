//! What the compiler saw, one line per fact.
//!
//! The lines are written by `tools/explicit-rust/architecture_facts`, which is
//! where what a fact means is decided; this is the reading of them, and the
//! questions asked of them twice or more.

use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use console_core_never::Never;
use console_core_words::Words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
pub enum Kind {
  #[words(word = "builds")]
  Builds,
  #[words(word = "links")]
  Links,
  #[words(word = "direct-link")]
  DirectLink,
  #[words(word = "runs")]
  Runs,
  #[words(word = "starts")]
  Starts,
  #[words(word = "subscribes")]
  Subscribes,
  #[words(word = "names")]
  Names,
  #[words(word = "handles")]
  Handles,
  #[words(word = "sources")]
  Sources,
  #[words(word = "asks")]
  Asks,
  #[words(word = "socket")]
  Socket,
  #[words(word = "connects")]
  Connects,
  #[words(word = "binds")]
  Binds,
  #[words(word = "timer")]
  Timer,
  #[words(word = "host-access")]
  HostAccess,
}

pub const KINDS: [Kind; 15] = [
  Kind::Builds,
  Kind::Links,
  Kind::DirectLink,
  Kind::Runs,
  Kind::Starts,
  Kind::Subscribes,
  Kind::Names,
  Kind::Handles,
  Kind::Sources,
  Kind::Asks,
  Kind::Socket,
  Kind::Connects,
  Kind::Binds,
  Kind::Timer,
  Kind::HostAccess,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Field {
  #[words(word = "package")]
  Package,
  #[words(word = "target")]
  Target,
  #[words(word = "kind")]
  Kind,
  #[words(word = "what")]
  Action,
}

pub const ANY_EVENT_GROUP: &str = "*";

pub const LIBRARY: &str = "lib";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fact {
  pub package: String,
  pub target: String,
  pub kind: Kind,
  pub what: String,
}

#[derive(Debug)]
pub enum Unread {
  NotJson(String, serde_json::Error),
  MissingField(String, Field),
  NoSuchKind(String),
}

impl std::fmt::Display for Unread {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unread::NotJson(line, fault) => write!(to, "could not read fact: {line}: {fault}"),
      Unread::MissingField(line, field) => {
        let Ok(word) = field.word();

        write!(to, "a fact with no {word}: {line}")
      }
      Unread::NoSuchKind(line) => write!(to, "a fact of a kind nothing here reads: {line}"),
    }
  }
}

impl std::error::Error for Unread {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FactLine {
  package: Option<String>,
  target: Option<String>,
  kind: Option<String>,
  what: Option<String>,
}

fn field(value: Option<String>, line: &str, which: Field) -> Result<String, Unread> {
  value.ok_or_else(|| Unread::MissingField(String::from(line), which))
}

fn kind(word: &str) -> Result<Option<Kind>, Never> {
  for one in KINDS {
    let Ok(spelled) = one.word();

    match Equality::from(spelled == word) {
      Equality::Equal => return Ok(Some(one)),
      Equality::Unequal => {}
    }
  }

  Ok(None)
}

fn one(line: &str) -> Result<Fact, Unread> {
  let value: FactLine =
    serde_json::from_str(line).map_err(|fault| Unread::NotJson(String::from(line), fault))?;
  let package = field(value.package, line, Field::Package)?;
  let target = field(value.target, line, Field::Target)?;
  let said = field(value.kind, line, Field::Kind)?;

  rest_fact(
    value.what,
    line,
    Origin { package, target },
    FieldName(&said),
  )
}

struct FieldName<'a>(&'a str);

struct Origin {
  package: String,
  target: String,
}

fn rest_fact(
  what: Option<String>,
  line: &str,
  Origin { package, target }: Origin,
  FieldName(said): FieldName<'_>,
) -> Result<Fact, Unread> {
  let what_2 = field(what, line, Field::Action)?;
  let Ok(kind) = kind(said);
  let kind_2 = kind.ok_or_else(|| Unread::NoSuchKind(String::from(line)))?;

  Ok(Fact {
    package,
    target,
    kind: kind_2,
    what: what_2,
  })
}

pub fn read(said: &str) -> Result<Vec<Fact>, Unread> {
  let mut facts = Vec::new();

  for line in said.lines().map(str::trim).reject(|line| line.is_empty()) {
    let fact = one(line)?;

    facts.push(fact);
  }

  facts.sort();
  facts.dedup();

  Ok(facts)
}

pub fn serialize(facts: &[Fact]) -> Result<String, Never> {
  let mut out = String::new();

  for fact in facts {
    let Ok(kind) = fact.kind.word();
    let line = serde_json::json!({
        "package": fact.package,
        "target": fact.target,
        "kind": kind,
        "what": fact.what,
    });

    out.push_str(&line.to_string());
    out.push('\n');
  }

  Ok(out)
}

pub fn packages(facts: &[Fact], kind: Kind) -> Result<BTreeMap<String, BTreeSet<String>>, Never> {
  let mut held: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

  for fact in facts.iter().reject(|fact| fact.kind != kind) {
    let _ = held
      .entry(fact.package.clone())
      .or_default()
      .insert(fact.what.clone());
  }

  Ok(held)
}

pub fn portable_violations(
  facts: &[Fact],
  portable: &BTreeSet<String>,
) -> Result<BTreeSet<String>, Never> {
  let Ok(libraries) = libraries(facts);
  let Ok(host_libraries) = host_libraries(facts);
  let Ok((links, direct)) = link_maps(facts, &libraries);
  let Ok(mut violations) = portable_host(facts, portable);
  let paths_from = match direct.len() {
    0 => &links,
    1.. => &direct,
  };
  let Ok(()) = link_violations(
    &mut violations,
    &links,
    paths_from,
    portable,
    &host_libraries,
  );

  Ok(violations)
}

enum HostLibrary {
  Yes,
  No,
}

fn host_libraries(facts: &[Fact]) -> Result<BTreeSet<&str>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| !matches!(host_library(fact), Ok(HostLibrary::Yes)))
      .map(|fact| fact.package.as_str())
      .collect(),
  )
}

fn host_library(fact: &Fact) -> Result<HostLibrary, Never> {
  match fact.kind {
    Kind::HostAccess => library_named(fact),
    Kind::Builds
    | Kind::Links
    | Kind::DirectLink
    | Kind::Runs
    | Kind::Starts
    | Kind::Subscribes
    | Kind::Names
    | Kind::Handles
    | Kind::Sources
    | Kind::Asks
    | Kind::Socket
    | Kind::Connects
    | Kind::Binds
    | Kind::Timer => Ok(HostLibrary::No),
  }
}

fn library_named(fact: &Fact) -> Result<HostLibrary, Never> {
  Ok(match fact.target.as_str() {
    LIBRARY => HostLibrary::Yes,
    _ => HostLibrary::No,
  })
}

fn link_maps<'a>(
  facts: &'a [Fact],
  libraries: &'a BTreeMap<String, String>,
) -> Result<
  (
    BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
    BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  ),
  Never,
> {
  let mut links: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
  let mut direct: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();

  for fact in facts {
    let Ok(()) = note_link_map(&mut links, &mut direct, fact, libraries);
  }

  Ok((links, direct))
}

fn note_link_map<'a>(
  links: &mut BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  direct: &mut BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  fact: &'a Fact,
  libraries: &'a BTreeMap<String, String>,
) -> Result<(), Never> {
  match (fact.kind, libraries.get(&fact.what)) {
    (Kind::Links, Some(library)) => {
      let _ = links
        .entry((&fact.package, &fact.target))
        .or_default()
        .insert(library);
    }
    (Kind::DirectLink, Some(library)) => {
      let _ = direct
        .entry((&fact.package, &fact.target))
        .or_default()
        .insert(library);
    }
    (Kind::Links, None)
    | (Kind::DirectLink, None)
    | (Kind::Builds, _)
    | (Kind::Runs, _)
    | (Kind::Starts, _)
    | (Kind::Subscribes, _)
    | (Kind::Names, _)
    | (Kind::Handles, _)
    | (Kind::Sources, _)
    | (Kind::Asks, _)
    | (Kind::Socket, _)
    | (Kind::Connects, _)
    | (Kind::Binds, _)
    | (Kind::Timer, _)
    | (Kind::HostAccess, _) => {}
  }

  Ok(())
}

fn portable_host(facts: &[Fact], portable: &BTreeSet<String>) -> Result<BTreeSet<String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| !matches!(portable_access(fact, portable), Ok(HostLibrary::Yes)))
      .map(|fact| format!("{} ({}) reaches {}", fact.package, fact.target, fact.what))
      .collect(),
  )
}

fn portable_access(fact: &Fact, portable: &BTreeSet<String>) -> Result<HostLibrary, Never> {
  let host = host_library(fact)?;

  match host {
    HostLibrary::No => Ok(HostLibrary::No),
    HostLibrary::Yes => Ok(
      portable
        .get(&fact.package)
        .map_or(HostLibrary::No, |_| HostLibrary::Yes),
    ),
  }
}

fn link_violations<'a>(
  violations: &mut BTreeSet<String>,
  links: &BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  paths_from: &BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  portable: &BTreeSet<String>,
  host_libraries: &BTreeSet<&str>,
) -> Result<(), Never> {
  for (&(package, target), linked) in links
    .iter()
    .reject(|((package, _), _)| !portable.contains(*package))
  {
    let walk = HostWalk {
      paths_from,
      host_libraries,
      portable,
    };
    let Ok(()) = one_link(violations, &walk, (package, target), linked);
  }

  Ok(())
}

struct HostWalk<'a> {
  paths_from: &'a BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  host_libraries: &'a BTreeSet<&'a str>,
  portable: &'a BTreeSet<String>,
}

fn one_link<'a>(
  violations: &mut BTreeSet<String>,
  walk: &HostWalk<'a>,
  (package, target): (&'a str, &'a str),
  linked: &BTreeSet<&'a str>,
) -> Result<(), Never> {
  let Ok(paths) = dependency_paths(walk.paths_from, (package, target));

  for &library in linked.iter().chain(paths.keys()) {
    let named = NamedLink {
      package,
      target,
      library,
    };
    let Ok(()) = note_host(violations, walk, &paths, named);
  }

  Ok(())
}

struct NamedLink<'a> {
  package: &'a str,
  target: &'a str,
  library: &'a str,
}

fn note_host<'a>(
  violations: &mut BTreeSet<String>,
  walk: &HostWalk<'a>,
  paths: &BTreeMap<&'a str, Vec<&'a str>>,
  named: NamedLink<'a>,
) -> Result<(), Never> {
  let host = uses_host(named.library, walk.host_libraries, walk.portable)?;

  match host {
    HostLibrary::Yes => {
      let Ok(chain) = link_chain(paths, named.library);
      let _ = violations.insert(format!(
        "{} ({}) links to {chain}, which supplies or uses host services",
        named.package, named.target
      ));
    }
    HostLibrary::No => {}
  }

  Ok(())
}

fn link_chain(paths: &BTreeMap<&str, Vec<&str>>, library: &str) -> Result<String, Never> {
  Ok(match paths.get(library) {
    Some(path) => path.join(" -> "),
    None => library.to_owned(),
  })
}

fn uses_host(
  library: &str,
  host_libraries: &BTreeSet<&str>,
  portable: &BTreeSet<String>,
) -> Result<HostLibrary, Never> {
  host_libraries.get(library).map_or_else(
    || operating_host(library, portable),
    |_| Ok(HostLibrary::Yes),
  )
}

enum Prefix {
  Yes,
  No,
}

impl From<bool> for Prefix {
  fn from(prefixed: bool) -> Self {
    match prefixed {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn operating_host(library: &str, portable: &BTreeSet<String>) -> Result<HostLibrary, Never> {
  let prefix = match Prefix::from(matches!(
    library,
    "console-operating-system" | "console-operating-system-linux-wayland"
  )) {
    Prefix::Yes => Prefix::Yes,
    Prefix::No => Prefix::from(library.starts_with("console-operating-system-")),
  };

  match prefix {
    Prefix::Yes => portable_library(library, portable),
    Prefix::No => Ok(HostLibrary::No),
  }
}

fn portable_library(library: &str, portable: &BTreeSet<String>) -> Result<HostLibrary, Never> {
  Ok(
    portable
      .get(library)
      .map_or(HostLibrary::Yes, |_| HostLibrary::No),
  )
}

#[doc = "Normal dependencies, including optional and platform-specific declarations."]
pub fn normal_dependencies(
  package: &cargo_metadata::Package,
) -> Result<impl Iterator<Item = &cargo_metadata::Dependency>, Never> {
  Ok(
    package
      .dependencies
      .iter()
      .reject(|dependency| dependency.kind != cargo_metadata::DependencyKind::Normal),
  )
}

#[doc = "Shortest paths to libraries, excluding the starting target and including the destination."]
pub fn dependency_paths<'a>(
  links: &BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  target: (&'a str, &'a str),
) -> Result<BTreeMap<&'a str, Vec<&'a str>>, Never> {
  let mut visited = BTreeSet::from([target]);
  let mut pending = VecDeque::from([(target, Vec::new())]);
  let mut paths = BTreeMap::new();

  for _ in links.keys() {
    let Ok(step) = next_step(&mut pending);

    match step {
      Walk::Done => break,
      Walk::Continue(from, chain) => {
        let mut walk = PathWalk {
          links,
          visited: &mut visited,
          pending: &mut pending,
          paths: &mut paths,
        };
        let Ok(()) = visit_libraries(&mut walk, from, chain);
      }
    }
  }

  Ok(paths)
}

enum Walk<'a> {
  Done,
  Continue((&'a str, &'a str), Vec<&'a str>),
}

fn next_step<'a>(
  pending: &mut VecDeque<((&'a str, &'a str), Vec<&'a str>)>,
) -> Result<Walk<'a>, Never> {
  Ok(match pending.pop_front() {
    Some(queued) => Walk::Continue(queued.0, queued.1),
    None => Walk::Done,
  })
}

struct PathWalk<'a, 'b> {
  links: &'b BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>>,
  visited: &'b mut BTreeSet<(&'a str, &'a str)>,
  pending: &'b mut VecDeque<((&'a str, &'a str), Vec<&'a str>)>,
  paths: &'b mut BTreeMap<&'a str, Vec<&'a str>>,
}

fn visit_libraries<'a>(
  walk: &mut PathWalk<'a, '_>,
  from: (&'a str, &'a str),
  chain: Vec<&'a str>,
) -> Result<(), Never> {
  for &library in walk.links.get(&from).into_iter().flatten() {
    let Ok(()) = visit_library(walk, &chain, library);
  }

  Ok(())
}

fn visit_library<'a>(
  walk: &mut PathWalk<'a, '_>,
  chain: &[&'a str],
  library: &'a str,
) -> Result<(), Never> {
  let dependency = (library, LIBRARY);

  match walk.visited.insert(dependency).then_some(dependency) {
    Some(next) => record_library(walk, chain, library, next),
    None => Ok(()),
  }
}

fn record_library<'a>(
  walk: &mut PathWalk<'a, '_>,
  chain: &[&'a str],
  library: &'a str,
  dependency: (&'a str, &'a str),
) -> Result<(), Never> {
  let mut path = chain.to_vec();
  path.push(library);

  walk.pending.extend(
    walk
      .links
      .get(&dependency)
      .map(|_| (dependency, path.clone())),
  );

  let _ = walk.paths.insert(library, path);

  Ok(())
}

pub fn whose(facts: &[Fact], kind: Kind, what: &str) -> Result<BTreeSet<String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| (&fact.kind, fact.what.as_str()) != (&kind, what))
      .map(|fact| fact.package.clone())
      .collect(),
  )
}

pub fn of_kind(facts: &[Fact], kind: Kind) -> Result<BTreeSet<String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| fact.kind != kind)
      .map(|fact| fact.what.clone())
      .collect(),
  )
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
  pub package: String,
  pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
  Its,
  Another,
}

impl Fact {
  pub fn of(&self) -> Result<Target, Never> {
    Ok(Target {
      package: self.package.clone(),
      name: self.target.clone(),
    })
  }

  pub fn whose(&self, target: &Target) -> Result<Ownership, Never> {
    Ok(
      match (self.package == target.package, self.target == target.name) {
        (true, true) => Ownership::Its,
        (true, false) | (false, true | false) => Ownership::Another,
      },
    )
  }
}

fn names_of(facts: &[Fact], target: &Target) -> Result<BTreeSet<String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| {
        let Ok(owner) = fact.whose(target);
        !matches!((fact.kind, owner), (Kind::Names, Ownership::Its))
      })
      .map(|fact| fact.what.clone())
      .collect(),
  )
}

pub fn subscriptions(facts: &[Fact]) -> Result<BTreeMap<Target, BTreeSet<String>>, Never> {
  let mut held: BTreeMap<Target, BTreeSet<String>> = BTreeMap::new();

  for fact in facts.iter().reject(|fact| fact.kind != Kind::Subscribes) {
    let Ok(target) = fact.of();
    let Ok(names) = names_of(facts, &target);
    let event_groups = held.entry(target).or_default();

    match (fact.what == ANY_EVENT_GROUP, names.is_empty()) {
      (true, false) => event_groups.extend(names),
      (true, true) | (false, true) | (false, false) => {
        let _ = event_groups.insert(fact.what.clone());
      }
    }
  }

  Ok(held)
}

pub fn libraries(facts: &[Fact]) -> Result<BTreeMap<String, String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| !matches!((&fact.kind, fact.target.as_str()), (Kind::Builds, LIBRARY)))
      .map(|fact| (fact.what.clone(), fact.package.clone()))
      .collect(),
  )
}

pub fn reachable(facts: &[Fact], target: &Target) -> Result<BTreeSet<String>, Never> {
  let Ok(libraries) = libraries(facts);
  let mut packages = BTreeSet::from([target.package.clone()]);

  for fact in facts {
    let Ok(()) = note_link(&mut packages, &libraries, fact, target);
  }

  Ok(packages)
}

enum Link {
  Yes,
  No,
}

fn note_link(
  packages: &mut BTreeSet<String>,
  libraries: &BTreeMap<String, String>,
  fact: &Fact,
  target: &Target,
) -> Result<(), Never> {
  let linked = linked_here(fact, target)?;

  match linked {
    Link::Yes => remember_package(packages, libraries, fact),
    Link::No => Ok(()),
  }
}

fn linked_here(fact: &Fact, target: &Target) -> Result<Link, Never> {
  match fact.kind {
    Kind::Links => owned_link(fact, target),
    Kind::Builds
    | Kind::DirectLink
    | Kind::Runs
    | Kind::Starts
    | Kind::Subscribes
    | Kind::Names
    | Kind::Handles
    | Kind::Sources
    | Kind::Asks
    | Kind::Socket
    | Kind::Connects
    | Kind::Binds
    | Kind::Timer
    | Kind::HostAccess => Ok(Link::No),
  }
}

fn owned_link(fact: &Fact, target: &Target) -> Result<Link, Never> {
  match fact.whose(target) {
    Ok(Ownership::Its) => Ok(Link::Yes),
    Ok(Ownership::Another) => Ok(Link::No),
    Err(_) => Ok(Link::No),
  }
}

fn remember_package(
  packages: &mut BTreeSet<String>,
  libraries: &BTreeMap<String, String>,
  fact: &Fact,
) -> Result<(), Never> {
  match libraries.get(&fact.what) {
    Some(package) => {
      let _ = packages.insert(package.clone());
    }
    None => {}
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Some,
  None,
}

pub fn does(kind: Kind) -> Result<Effect, Never> {
  Ok(match kind {
    Kind::Runs
    | Kind::Starts
    | Kind::Subscribes
    | Kind::Sources
    | Kind::Asks
    | Kind::Socket
    | Kind::Connects
    | Kind::Binds
    | Kind::Timer => Effect::Some,
    Kind::Builds
    | Kind::Links
    | Kind::DirectLink
    | Kind::Names
    | Kind::Handles
    | Kind::HostAccess => Effect::None,
  })
}

fn doing_libraries(facts: &[Fact]) -> Result<BTreeSet<String>, Never> {
  let mut found = BTreeSet::new();

  for fact in facts.iter().reject(|fact| fact.target != LIBRARY) {
    let Ok(said) = does(fact.kind);

    match said {
      Effect::Some => {
        let _ = found.insert(fact.package.clone());
      }
      Effect::None => {}
    }
  }

  Ok(found)
}

pub fn pruned(facts: Vec<Fact>) -> Result<Vec<Fact>, Never> {
  let Ok(libraries) = libraries(&facts);
  let Ok(doing) = doing_libraries(&facts);

  Ok(
    facts
      .into_iter()
      .reject(|fact| !match (fact.kind, libraries.get(&fact.what)) {
        (Kind::Links, Some(package)) => doing.contains(package),
        (Kind::Links, None) | (Kind::DirectLink, _) => false,
        (
          Kind::Builds
          | Kind::Runs
          | Kind::Starts
          | Kind::Subscribes
          | Kind::Names
          | Kind::Handles,
          _,
        )
        | (
          Kind::Sources
          | Kind::Asks
          | Kind::Socket
          | Kind::Connects
          | Kind::Binds
          | Kind::Timer
          | Kind::HostAccess,
          _,
        ) => true,
      })
      .collect(),
  )
}
