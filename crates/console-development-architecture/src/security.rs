//! Keep compiler observations, possible dependency routes and exercised
//! kernel contracts separate. A dependency never transfers a guarantee.

use super::{
  Built, ConsoleMetadata, FACTS, InputError, LocalFiles, MapError, Never, OutputError,
  SourceError,
};
use console_development_architecture::facts::{self, Fact, Kind, Target};
use console_core_iteration::Emptiness;
use console_core_iteration::reject::*;
use console_core_words::Words;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod contracts;
mod dependencies;
pub(super) use contracts::Failure;
use dependencies::{Dependencies, Graph, Verified};

const REPORT: &str = "docs/architecture/security-review.md";

struct Baseline(&'static str);

impl AsRef<Path> for Baseline {
  fn as_ref(&self) -> &Path {
    Path::new(self.0)
  }
}

const BASELINES: [Baseline; 3] = [
  Baseline("tools/unsafe-rust-baseline.txt"),
  Baseline("tools/unsafe-rust-kernel-baseline.txt"),
  Baseline("tools/unsafe-rust-vulkan-baseline.txt"),
];

fn read(path: &Path) -> Result<String, MapError> {
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(path)).map_err(|error| {
    MapError::Input(InputError::Source(SourceError::ReadFile(
      path.to_owned(),
      error,
    )))
  })
}

pub(super) fn review(root: &Path, directory: Option<&Path>) -> Result<(), MapError> {
  let records = match directory {
    Some(into) => {
      let expected = super::expected(root)?;
      super::checked_all(into, &expected)
    }
    None => {
      let saved = read(&root.join(FACTS))?;
      facts::read(&saved)
        .map_err(|error| MapError::Input(InputError::Source(SourceError::Facts(error))))
    }
  };

  let collected = records?;
  write(root, &collected)
}

pub(super) fn write(root: &Path, collected: &[Fact]) -> Result<(), MapError> {
  let metadata = super::workspace_metadata(root)?;
  let mut targets = BTreeSet::new();
  let mut services = BTreeMap::new();

  for package in &metadata.packages {
    let declared = ConsoleMetadata::read(package.name.as_str(), &package.metadata)
      .map_err(MapError::Metadata)?;
    let production = declared.production_services().map_err(MapError::Metadata)?;
    let _ = services.insert(package.name.to_string(), production);
    let Ok(built) = super::targets_of(package);
    targets.extend(built);
  }

  let mut inventory = Inventory::default();

  for baseline in BASELINES {
    inventory.load(root, baseline)?;
  }

  let Ok(graph) = dependencies::graph(&metadata.packages, &targets);
  let Ok(mut report) = render(&targets, collected, &inventory.files, &services, &graph);
  let checked = contracts::report().map_err(MapError::Contract)?;
  report = report.replace("<!-- contracts -->", &checked);

  for path in inventory.missing {
    report.insert_str(
      0,
      &format!("**Incomplete unsafe inventory. Missing `{path}`.**\n\n"),
    );
  }

  LocalFiles::run(console_operating_system_atomic_writes::whole(
    &root.join(REPORT),
    report.as_bytes(),
  ))
  .map_err(|error| MapError::Output(OutputError::Writing(error)))
}

#[derive(Default)]
struct Inventory {
  files: BTreeSet<String>,
  missing: Vec<&'static str>,
}

impl Inventory {
  fn load(&mut self, root: &Path, baseline: Baseline) -> Result<(), MapError> {
    let path = root.join(&baseline);

    match LocalFiles::run(console_operating_system_atomic_writes::filesystem::read_text(&path)) {
      Ok(source) => {
        self.files.extend(
          source
            .lines()
            .flat_map(|line| line.split_once('\t').map(|(name, _)| name.to_owned())),
        );
        Ok(())
      }
      Err(error) => match error.kind().cmp(&std::io::ErrorKind::NotFound) {
        Ordering::Equal => {
          self.missing.push(baseline.0);
          Ok(())
        }
        Ordering::Less | Ordering::Greater => Err(MapError::Input(InputError::Source(
          SourceError::ReadFile(path, error),
        ))),
      },
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Words)]
enum Signal {
  #[words(label = "files")]
  Files,
  #[words(label = "socket")]
  Socket,
  #[words(label = "events")]
  Events,
  #[words(label = "program")]
  Program,
  #[words(label = "arguments")]
  Arguments,
  #[words(label = "environment")]
  Environment,
  #[words(label = "process")]
  Process,
  #[words(label = "system")]
  System,
  #[words(label = "scheduling")]
  Scheduling,
  #[words(label = "console")]
  Console,
  #[words(label = "unclassified")]
  Other,
}

fn host(reference: &str) -> Result<Option<Signal>, Never> {
  match reference {
    "environment std::env::args" | "environment std::env::args_os" => {
      return Ok(Some(Signal::Arguments));
    }
    "process std::process::Command::spawn"
    | "process std::process::Command::status"
    | "process std::process::Command::output" => return Ok(Some(Signal::Program)),
    _ => {}
  }

  host_category(reference.split_whitespace().next())
}

fn host_category(category: Option<&str>) -> Result<Option<Signal>, Never> {
  const HOST_SIGNALS: [(&str, Signal); 8] = [
    ("filesystem", Signal::Files),
    ("network", Signal::Socket),
    ("environment", Signal::Environment),
    ("console", Signal::Console),
    ("process", Signal::Process),
    ("threads", Signal::Scheduling),
    ("clock", Signal::Scheduling),
    ("system", Signal::System),
  ];

  match category {
    Some("platform") => Ok(None),
    Some(word) => {
      let found = HOST_SIGNALS.iter().find(|(name, _)| *name == word);
      Ok(Some(found.map_or(Signal::Other, |(_, signal)| *signal)))
    }
    None => Ok(Some(Signal::Other)),
  }
}

fn signal(fact: &Fact) -> Result<Option<Signal>, Never> {
  Ok(match fact.kind {
    Kind::HostAccess => return host(&fact.what),
    Kind::Runs | Kind::Starts => Some(Signal::Program),
    Kind::Binds | Kind::Connects | Kind::Socket | Kind::Asks => Some(Signal::Socket),
    Kind::Subscribes | Kind::Sources => Some(Signal::Events),
    Kind::Timer => Some(Signal::Scheduling),
    Kind::Links | Kind::DirectLink | Kind::Builds | Kind::Names | Kind::Handles => None,
  })
}

struct Rule {
  requires: [Signal; 2],
  review: &'static str,
  question: &'static str,
}

const RULES: &[Rule] = &[
  Rule {
    requires: [Signal::Socket, Signal::Files],
    review: "Peer authority over files",
    question: "Are file operations confined to the calling peer's grant, even after revocation?",
  },
  Rule {
    requires: [Signal::Socket, Signal::Program],
    review: "Peer influence on launches",
    question: "Can only authorized requests select a program and its arguments?",
  },
  Rule {
    requires: [Signal::Arguments, Signal::Program],
    review: "Argument handling",
    question: "Can a caller's input change command options or select a different executable?",
  },
  Rule {
    requires: [Signal::Environment, Signal::Program],
    review: "Launch environment",
    question: "Are the executable, inherited environment and descriptors constrained?",
  },
  Rule {
    requires: [Signal::Events, Signal::Scheduling],
    review: "Late or repeated events",
    question: "Does cancellation invalidate pending work and settle its resources exactly once?",
  },
];

#[derive(Default)]
struct Evidence<'a> {
  builds: BTreeSet<&'a str>,
  links: BTreeSet<&'a str>,
  examples: BTreeMap<Signal, &'a str>,
}

fn index(facts: &[Fact]) -> Result<BTreeMap<Target, Evidence<'_>>, Never> {
  let mut targets = BTreeMap::<Target, Evidence>::new();

  for fact in facts {
    let Ok(boundary) = signal(fact);
    let Ok(target) = fact.of();

    match (fact.kind, boundary) {
      (Kind::Links, _) => {
        let _ = targets.entry(target).or_default().links.insert(&fact.what);
      }
      (Kind::Builds, _) => {
        let _ = targets.entry(target).or_default().builds.insert(&fact.what);
      }
      (_, Some(key)) => {
        let Ok(example) = reference_example(fact);
        let _ = targets
          .entry(target)
          .or_default()
          .examples
          .entry(key)
          .or_insert(example);
      }
      (_, None) => {}
    }
  }

  Ok(targets)
}

fn reference_example(fact: &Fact) -> Result<&str, Never> {
  Ok(match (fact.kind, fact.what.split_once(' ')) {
    (Kind::HostAccess, Some((_, path))) => path,
    _ => &fact.what,
  })
}

impl Evidence<'_> {
  fn details(&self) -> Result<String, Never> {
    let mut entries = Vec::new();

    for (key, example) in &self.examples {
      let Ok(label) = key.label();
      let Ok(text) = cell(example);
      entries.push(format!("{label} `{text}`"));
    }

    Ok(match entries.as_slice() {
      [] => String::from("No matched references"),
      _ => entries.join("<br>"),
    })
  }

  fn reviews(&self) -> Result<Vec<&'static str>, Never> {
    Ok(
      RULES
        .iter()
        .reject(|rule| {
          !rule
            .requires
            .iter()
            .all(|key| self.examples.contains_key(key))
        })
        .map(|rule| rule.review)
        .collect(),
    )
  }
}

fn matching<'a>(
  targets: &'a BTreeSet<Built>,
  indexed: &'a BTreeMap<Target, Evidence<'a>>,
) -> Result<Verified<'a>, Never> {
  let mut verified = Verified::new();

  for built in targets {
    let target = Target {
      package: built.package.clone(),
      name: built.target.clone(),
    };
    let record = indexed
      .get(&target)
      .reject(|evidence| evidence.builds.len() != 1)
      .reject(|evidence| !evidence.builds.contains(built.crate_name.as_str()));
    verified
      .extend(record.map(|evidence| ((built.package.as_str(), built.target.as_str()), evidence)));
  }

  Ok(verified)
}

#[derive(Default)]
struct Reviews<'a> {
  local: BTreeMap<&'static str, BTreeSet<&'a Built>>,
  indirect: BTreeMap<&'static str, BTreeSet<&'a Built>>,
}

impl<'a> Reviews<'a> {
  fn cells(
    &mut self,
    built: &'a Built,
    verified: &Verified<'_>,
    graph: &Graph<'_>,
  ) -> Result<String, Never> {
    let key = (built.package.as_str(), built.target.as_str());
    let evidence = match verified.get(&key) {
      Some(evidence) => evidence,
      None => return Ok(String::from("**Unknown coverage** | | Unknown |")),
    };
    let Ok(details) = evidence.details();
    let Ok(reviews) = evidence.reviews();
    let Ok(dependencies) = Dependencies::collect(graph, verified, key, evidence);
    let Ok(summary) = dependencies.summary();
    let mut paths = Vec::new();

    for &review in &reviews {
      let _ = self.local.entry(review).or_default().insert(built);
    }

    for rule in RULES {
      let Ok(candidate) = dependencies.review(evidence, rule);

      match candidate {
        Some(review) => {
          let _ = self.indirect.entry(rule.review).or_default().insert(built);
          paths.push(review);
        }
        None => {}
      }
    }

    Ok(format!(
      "{details} | {} | {summary} | {}",
      reviews.join("<br>"),
      paths.join("<br>")
    ))
  }

  fn summarize(&self, output: &mut String) -> Result<(), Never> {
    output.push_str(
      "| Review required | Same target | With library | Evidence required | What to verify |\n|---|---:|---:|---|---|\n",
    );

    for rule in RULES {
      let [first, second] = rule.requires;
      let Ok(left) = first.label();
      let Ok(right) = second.label();
      output.push_str(&format!(
        "| {} | {} | {} | {left} and {right} | {} |\n",
        rule.review,
        self.local.get(rule.review).map_or(0, BTreeSet::len),
        self.indirect.get(rule.review).map_or(0, BTreeSet::len),
        rule.question
      ));
    }

    Ok(())
  }
}

fn render(
  targets: &BTreeSet<Built>,
  facts: &[Fact],
  files: &BTreeSet<String>,
  services: &BTreeMap<String, String>,
  graph: &Graph<'_>,
) -> Result<String, Never> {
  let Ok(indexed) = index(facts);
  let mut rows = String::new();
  let Ok(verified) = matching(targets, &indexed);
  let mut packages = BTreeSet::new();
  let mut reviews = Reviews::default();

  for built in targets {
    let _ = packages.insert(built.package.as_str());
    let Ok(cells) = reviews.cells(built, &verified, graph);
    let declared = match services.get(&built.package).map(String::as_str) {
      Some("[]") => String::from("—"),
      Some(names) => names
        .trim_matches(['[', ']'])
        .replace('"', "")
        .replace(',', ", "),
      None => String::from("Unknown"),
    };
    rows.push_str(&format!(
      "| {} | {} | {declared} | {cells} |\n",
      built.package, built.target
    ));
  }

  let mut output = String::from(include_str!("security.md"));
  output.push_str(&format!(
    "\n**{} packages. Matching compiler records for {} of {} targets.**\n\n",
    packages.len(),
    verified.len(),
    targets.len()
  ));
  let Ok(()) = reviews.summarize(&mut output);
  let Ok(()) = append_routes(&mut output, facts, &verified);
  let Ok(()) = append_inventory(&mut output, &packages, files);
  output.push_str("\n## Target evidence\n\n| Package | Target | Package host limits | Local examples | Same target | Library signals | With library |\n|---|---|---|---|---|---|---|\n");
  output.push_str(&rows);
  Ok(output)
}

fn append_routes(
  output: &mut String,
  facts: &[Fact],
  verified: &Verified<'_>,
) -> Result<(), Never> {
  let records = facts
    .iter()
    .reject(|fact| !verified.contains_key(&(fact.package.as_str(), fact.target.as_str())));
  let providers: BTreeSet<_> = records
    .clone()
    .reject(|fact| fact.kind != Kind::Sources)
    .reject(|fact| fact.package != "console-device-events-service")
    .reject(|fact| fact.target != facts::LIBRARY)
    .map(|fact| fact.what.as_str())
    .collect();
  let subscribers: BTreeSet<_> = records
    .reject(|fact| fact.kind != Kind::Subscribes)
    .map(|fact| (&fact.package, &fact.target, fact.what.as_str()))
    .collect();

  output.push_str("\n## Event data routes\n\nThe [compiler collector](../../tools/explicit-rust/architecture_facts/src/lib.rs) identifies subscription calls and event groups that the service can supply. Matching a group shows a possible route. Verify actual delivery, subscriber permissions and cancellation separately.\n\n| Source | Event group | Subscriber | Target |\n|---|---|---|---|\n");

  for (package, target, group) in subscribers {
    let source = providers
      .get(group)
      .map_or("**Unknown**", |_| "console-device-events-service");
    let Ok(display_group) = cell(group);
    output.push_str(&format!(
      "| {source} | {display_group} | {package} | {target} |\n"
    ));
  }

  Ok(())
}

fn cell(text: &str) -> Result<String, Never> {
  Ok(
    text
      .replace('|', "&#124;")
      .replace('`', "&#96;")
      .replace(['\n', '\r'], " "),
  )
}

fn append_inventory(
  output: &mut String,
  packages: &BTreeSet<&str>,
  files: &BTreeSet<String>,
) -> Result<(), Never> {
  output.push_str("\n## Unsafe Rust inventory by package\n\nThese counts cover distinct source files in the review baselines, including inactive code and tests. They do not establish which targets execute those operations. Check ownership, lifetime and isolation separately.\n\n| Package | Files |\n|---|---:|\n");

  for package in packages {
    let prefix = format!("crates/{package}/");
    let mut matching = files
      .iter()
      .reject(|path| !path.starts_with(&prefix))
      .peekable();

    match Emptiness::from(matching.peek().is_none()) {
      Emptiness::Empty => {}
      Emptiness::NonEmpty => output.push_str(&format!("| {package} | {} |\n", matching.count())),
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn fixture(name: &str) -> Result<Built, Never> {
    Ok(Built {
      package: String::from("sample"),
      target: name.to_owned(),
      crate_name: name.to_owned(),
    })
  }

  fn fact(built: &Built, kind: Kind, what: &str) -> Result<Fact, Never> {
    Ok(Fact {
      package: built.package.clone(),
      target: built.target.clone(),
      kind,
      what: what.to_owned(),
    })
  }

  #[test]
  fn a_combination_requires_one_target_and_ignores_platform_names_and_links() {
    let Ok(a) = fixture("a");
    let Ok(b) = fixture("b");
    let Ok(first) = fact(&a, Kind::Builds, "a");
    let Ok(second) = fact(&b, Kind::Builds, "b");
    let Ok(socket) = fact(&a, Kind::Binds, "unix");
    let Ok(platform) = fact(&a, Kind::HostAccess, "platform rustix::fs");
    let Ok(link) = fact(&a, Kind::Links, "b");
    let Ok(file) = fact(&b, Kind::HostAccess, "filesystem std::fs::read");
    let Ok(local) = fact(&a, Kind::HostAccess, "filesystem std::fs::read");
    let targets = BTreeSet::from([a, b]);
    let declared = BTreeMap::from([(String::from("sample"), String::from("[\"FileSystem\"]"))]);
    let mut facts = vec![first, second, socket, platform, link, file];
    let Ok(split) = render(&targets, &facts, &BTreeSet::new(), &declared, &Graph::new());
    assert!(split.contains("| Peer authority over files | 0 |"));
    facts.extend([local.clone(), local]);
    let Ok(joined) = render(&targets, &facts, &BTreeSet::new(), &declared, &Graph::new());
    assert!(joined.contains("| Peer authority over files | 1 |"));
    assert!(joined.contains("files `std::fs::read`"));
  }

  #[test]
  fn library_reviews_need_a_verified_endpoint_and_a_local_signal() {
    let Ok(client) = fixture("client");
    let mut library = Built {
      package: String::from("storage"),
      target: String::from(facts::LIBRARY),
      crate_name: String::from("storage_api"),
    };
    let Ok(build) = fact(&client, Kind::Builds, "client");
    let Ok(socket) = fact(&client, Kind::Binds, "unix");
    let Ok(link) = fact(&client, Kind::Links, "storage_api");
    let Ok(lib) = fact(&library, Kind::Builds, "storage_api");
    let Ok(file) = fact(&library, Kind::HostAccess, "filesystem std::fs::read");
    let Ok(stale) = fact(&library, Kind::Builds, "old");
    let mut targets = BTreeSet::from([client, library.clone()]);
    library.target = String::from("sibling");
    let Ok(sibling) = fact(&library, Kind::Runs, "Editor");
    let Ok(binary) = fact(&library, Kind::Builds, "storage_api");
    let _ = targets.insert(library);
    let graph = Graph::from([
      (("sample", "client"), BTreeSet::from(["facade"])),
      (("facade", "lib"), BTreeSet::from(["storage"])),
      (("storage", "lib"), BTreeSet::from(["facade"])),
    ]);
    let mut records = vec![build, lib, file, sibling, binary];
    let review = |observations: &[Fact]| {
      render(
        &targets,
        observations,
        &BTreeSet::new(),
        &BTreeMap::new(),
        &graph,
      )
    };
    let Ok(none) = review(&records);
    assert!(none.contains("| Peer authority over files | 0 | 0 |"));
    records.push(socket);
    let Ok(possible) = review(&records);
    assert!(possible.contains("| Peer authority over files | 0 | 1 |"));
    assert!(possible.contains("files, Cargo only) via facade → storage"));
    assert!(possible.contains("| Peer influence on launches | 0 | 0 |"));
    records.push(link);
    let Ok(linked) = review(&records);
    assert!(linked.contains("files, linked) via facade → storage"));
    records.push(stale);
    let Ok(unknown) = review(&records);
    assert!(unknown.contains("| Peer authority over files | 0 | 0 |"));
    assert!(unknown.contains("**Unknown** for 2 libraries"));
  }

  #[test]
  fn event_routes_require_matching_source_and_subscription_records() {
    let Ok(client) = fixture("client");
    let provider = Built {
      package: String::from("console-device-events-service"),
      target: String::from(facts::LIBRARY),
      crate_name: String::from("console_device_events_service"),
    };
    let Ok(first) = fact(&client, Kind::Builds, "client");
    let Ok(second) = fact(&provider, Kind::Builds, "console_device_events_service");
    let Ok(group) = fact(&provider, Kind::Sources, "Battery");
    let Ok(subscription) = fact(&client, Kind::Subscribes, "Battery");
    let Ok(named) = fact(&client, Kind::Names, "Clock");
    let Ok(other) = fact(&client, Kind::Subscribes, "Player");
    let records = [first, second, group, subscription, named, other];
    let targets = BTreeSet::from([client, provider]);
    let Ok(indexed) = index(&records);
    let Ok(verified) = matching(&targets, &indexed);
    let mut routes = String::new();
    let Ok(()) = append_routes(&mut routes, &records, &verified);
    assert!(routes.contains("| console-device-events-service | Battery | sample | client |"));
    assert!(routes.contains("| **Unknown** | Player | sample | client |"));
    assert!(!routes.contains("Clock"));
  }

  #[test]
  fn command_line_arguments_do_not_imply_an_environment_read() {
    let Ok(a) = fixture("a");
    let Ok(args) = fact(&a, Kind::HostAccess, "environment std::env::args_os");
    let Ok(command) = fact(&a, Kind::HostAccess, "process std::process::Command::spawn");
    let Ok(env) = fact(&a, Kind::HostAccess, "environment std::env::var");
    let Ok(variable) = signal(&env);
    assert!(matches!(variable, Some(Signal::Environment)));
    let records = [args, command];
    let Ok(signals) = index(&records);
    assert_eq!(signals.len(), 1);

    for evidence in signals.values() {
      let Ok(reviews) = evidence.reviews();
      assert_eq!(reviews, ["Argument handling"]);
    }
  }

  #[test]
  fn absent_or_conflicting_build_records_cannot_produce_a_review() {
    let Ok(built) = fixture("reader");
    let Ok(old) = fact(&built, Kind::Builds, "old");
    let Ok(current) = fact(&built, Kind::Builds, "reader");
    let Ok(socket) = fact(&built, Kind::Binds, "unix");
    let Ok(program) = fact(&built, Kind::Runs, "Editor");
    let targets = BTreeSet::from([built]);

    for records in [vec![], vec![old.clone()], vec![current, old]] {
      let mut facts = records;
      facts.extend([socket.clone(), program.clone()]);
      let Ok(output) = render(
        &targets,
        &facts,
        &BTreeSet::new(),
        &BTreeMap::new(),
        &Graph::new(),
      );
      assert!(output.contains("Matching compiler records for 0 of 1 targets"));
      assert!(output.contains("| **Unknown coverage** |"));
      assert!(output.contains("| Peer influence on launches | 0 |"));
    }
  }

  #[test]
  fn inventory_counts_only_files_in_the_exact_package() {
    let files = BTreeSet::from([
      String::from("crates/sample/src/lib.rs"),
      String::from("crates/sample-extra/src/lib.rs"),
    ]);
    let mut output = String::new();
    let Ok(()) = append_inventory(&mut output, &BTreeSet::from(["sample"]), &files);
    assert!(output.contains("| sample | 1 |"));
  }

  #[test]
  fn review_never_consumes_the_other_modes() {
    for flag in ["--operating-system", "--check-portable"] {
      let args = [String::from("--security-review"), flag.to_owned()];
      let expected = super::super::Reason::ExtraArgument(String::from("--security-review"));
      assert!(matches!(super::super::request(&args), Err(fault) if fault.reason == expected));
    }
  }
}
