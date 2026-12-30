//! A public package owns a responsibility. Its components share that home.
//! The local dependency graph includes development, build, optional and
//! target-specific dependencies across all manifests.
//! Low-level readers, build tools and atomic writes reach local files directly.
//! Requiring the operating-system facade there would create dependency cycles.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cargo_metadata::{DependencyKind, Metadata, MetadataCommand};
use console_core_directory_listing::{Descend, LocalDirectories, recursive};
use console_core_never::Never;

use super::Failure;

#[doc = "Only hosted adapters that own a native operation can use rustix directly."]
const RUSTIX_ADAPTERS: &[&str] = &[
  "console-operating-system-atomic-writes",
  "console-operating-system-configuration",
  "console-operating-system-descriptors",
  "console-operating-system-error-numbers",
  "console-operating-system-error-reporting",
  "console-operating-system-macos-files",
  "console-operating-system-unix-files",
  "console-operating-system-linux",
  "console-operating-system-linux-background-job",
  "console-operating-system-linux-calendar",
  "console-operating-system-linux-camera",
  "console-operating-system-linux-compute",
  "console-operating-system-linux-display",
  "console-operating-system-linux-file-watching",
  "console-operating-system-linux-files",
  "console-operating-system-linux-input",
  "console-operating-system-linux-interprocess-communication",
  "console-operating-system-linux-login",
  "console-operating-system-linux-process-supervision",
  "console-operating-system-linux-processes",
  "console-operating-system-linux-program-runtime",
  "console-operating-system-linux-screen-capture",
  "console-operating-system-linux-systemd",
  "console-operating-system-linux-timers",
  "console-operating-system-linux-vulkan",
  "console-operating-system-linux-wall-clock",
  "console-operating-system-processes",
  "console-operating-system-randomness",
  "console-operating-system-signals",
  "console-operating-system-unix",
];

const CRATE_FACADES: &[(&str, &str)] = &[
  (
    "console-operating-system-hosted",
    "console-operating-system",
  ),
  (
    "console-operating-system-macos-",
    "console-operating-system-macos",
  ),
  (
    "console-operating-system-windows-",
    "console-operating-system-windows",
  ),
  ("console-operating-system-signals", "console-signals"),
  (
    "console-operating-system-atomic-writes",
    "console-core-atomic-writes",
  ),
  ("console-browser-renderer-", "console-browser-renderer"),
  ("console-compositor-", "console-compositor"),
  ("console-wallpaper-", "console-wallpaper"),
  (
    "console-core-aomedia-video-1-digital-signal-processing-",
    "console-core-aomedia-video-1-digital-signal-processing",
  ),
  (
    "console-core-audio-decoding-",
    "console-core-audio-decoding",
  ),
  ("console-core-mermaid-", "console-core-mermaid"),
  ("console-core-networking-", "console-core-networking"),
  (
    "console-core-video-decoding-",
    "console-core-video-decoding",
  ),
  ("console-input-configuration-", "console-input-configuration"),
  ("console-input-keymaps-", "console-input-keymaps"),
  ("console-kernel-", "console-kernel"),
  ("console-package-manager-", "console-package-manager"),
  ("console-session-", "console-session"),
  ("console-core-shells-", "console-core-shells"),
  ("console-application-books-", "console-application-books"),
  (
    "console-application-settings-",
    "console-application-settings",
  ),
  (
    "console-panel-user-interface-",
    "console-panel-user-interface",
  ),
  ("console-core-geometry-", "console-core-geometry"),
  (
    "console-core-computer-concepts-",
    "console-core-computer-concepts",
  ),
  ("console-program-lifetime-", "console-program-lifetime"),
  ("console-core-effect-", "console-core-effect"),
  ("console-core-excalidraw-", "console-core-excalidraw"),
  (
    "console-operating-system-error-reporting",
    "console-core-logging",
  ),
  (
    "console-operating-system-processes",
    "console-core-processes",
  ),
  (
    "console-operating-system-randomness",
    "console-core-randomness",
  ),
  (
    "console-operating-system-consoleos-",
    "console-operating-system-consoleos",
  ),
  (
    "console-operating-system-linux-",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-unix-",
    "console-operating-system-unix",
  ),
  (
    "console-operating-system-standard-library-processor-budget",
    "console-operating-system-processor-budget-local",
  ),
  (
    "console-operating-system-standard-library-wall-clock",
    "console-operating-system-wall-clock-local",
  ),
  (
    "console-core-single-instruction-multiple-data-",
    "console-core-single-instruction-multiple-data",
  ),
];

const LINUX_TARGET_ROUTES: &[(&str, &str)] = &[
  (
    "console-operating-system-files-local",
    "console-operating-system-linux-files",
  ),
  (
    "console-operating-system-calendar-local",
    "console-operating-system-linux-calendar",
  ),
  (
    "console-operating-system-process-supervision-local",
    "console-operating-system-linux-process-supervision",
  ),
  (
    "console-operating-system-processor-budget-local",
    "console-operating-system-linux-processor-budget",
  ),
  (
    "console-operating-system-wall-clock-local",
    "console-operating-system-linux-wall-clock",
  ),
];

#[derive(Default)]
struct Inventory {
  platform_violations: BTreeSet<String>,
  manifests: BTreeSet<PathBuf>,
  packages: BTreeSet<String>,
  dependencies: BTreeMap<String, BTreeSet<String>>,
  violations: BTreeSet<String>,
}

impl Inventory {
  fn inspect(&mut self, workspace: &Metadata) -> Result<(), Never> {
    for package in workspace.workspace_packages() {
      let Ok(()) = self.inspect_package(package);
    }

    Ok(())
  }

  fn inspect_package(&mut self, package: &cargo_metadata::Package) -> Result<(), Never> {
    let manifest = package.manifest_path.clone().into_std_path_buf();

    match self.manifests.replace(manifest) {
      Some(_already_inspected) => Ok(()),
      None => self.inspect_claimed(package),
    }
  }

  fn inspect_claimed(&mut self, package: &cargo_metadata::Package) -> Result<(), Never> {
    let consumer = package.name.as_str();

    self.violations.extend(
      self
        .packages
        .replace(consumer.to_owned())
        .map(|claimed| format!("Multiple manifests claim {claimed}")),
    );

    for provider in [
      "consoleos",
      "linux",
      "macos",
      "unix",
      "windows",
      "standard-library",
    ] {
      let prefix = format!("console-operating-system-{provider}");
      let suffix = format!("-{provider}");
      self.platform_violations.extend(
        consumer
          .strip_suffix(&suffix)
          .and_then(|base| base.strip_prefix("console-operating-system-"))
          .map(|_| format!("{consumer} must use the {prefix}- prefix")),
      );
    }

    let local = self.dependencies.entry(consumer.to_owned()).or_default();
    local.extend(package.dependencies.iter().flat_map(|dependency| {
      dependency
        .path
        .as_ref()
        .map(|_| dependency.name.to_string())
    }));

    for dependency in &package.dependencies {
      let Ok(()) = self.inspect_dependency(consumer, dependency);
    }

    Ok(())
  }

  fn inspect_dependency(
    &mut self,
    consumer: &str,
    dependency: &cargo_metadata::Dependency,
  ) -> Result<(), Never> {
    let target = dependency.name.as_str();
    let Ok(linux) = linux_condition(dependency);
    let import = Import { consumer, target };
    let Ok(()) = import.check_platform(
      linux,
      dependency.kind,
      dependency.optional.then_some(()),
      &mut self.platform_violations,
    );

    let Ok(file_route) = local_files_route(consumer, dependency);

    match (
      linux,
      LINUX_TARGET_ROUTES.contains(&(consumer, target)),
      file_route,
    ) {
      (Target::Linux, true, _) | (_, _, Some(())) => Ok(()),
      _ => import.check(&mut self.violations),
    }
  }
}

fn local_files_route(
  consumer: &str,
  dependency: &cargo_metadata::Dependency,
) -> Result<Option<()>, Never> {
  let condition = dependency.target.as_ref().map(ToString::to_string);
  Ok(
    match (consumer, dependency.name.as_str(), condition.as_deref()) {
      (
        "console-operating-system-files-local",
        "console-operating-system-unix-files",
        Some("cfg(unix)"),
      )
      | (
        "console-operating-system-files-local",
        "console-operating-system-windows-files",
        Some("cfg(windows)"),
      )
      | (
        "console-operating-system-files-local",
        "console-operating-system-macos-files",
        Some("cfg(target_vendor = \"apple\")"),
      ) => Some(()),
      _ => None,
    },
  )
}

impl Import<'_> {
  #[doc = "Cargo metadata supplies the package name even for renamed dependencies."]
  fn check_platform(
    &self,
    linux: Target,
    kind: DependencyKind,
    optional: Option<()>,
    violations: &mut BTreeSet<String>,
  ) -> Result<(), Never> {
    let Self { consumer, target } = *self;
    let Ok(required) = match target {
      "console-operating-system-linux" => Ok(
        (!matches!(
          (consumer, linux),
          ("console-operating-system-hosted", Target::Linux)
        ))
        .then_some("console-operating-system-hosted under cfg(target_os = \"linux\")"),
      ),
      "console-wayland" => Ok(
        (consumer != "console-operating-system-linux")
          .then_some("console-operating-system-linux"),
      ),
      "rustix" => self.rustix_owner(kind),
      _ => self.provider_owner(optional),
    };

    violations.extend(
      required.map(|owner| format!("{consumer} depends on {target}. Its owner must be {owner}.")),
    );
    Ok(())
  }

  #[doc = "The lint's development fixtures intentionally contain raw syscalls."]
  fn rustix_owner(&self, kind: DependencyKind) -> Result<Option<&'static str>, Never> {
    Ok(match (self.consumer, kind) {
      ("explicit091_closes_on_exec", DependencyKind::Development) => None,
      _ => (!RUSTIX_ADAPTERS.contains(&self.consumer))
        .then_some("an approved operating-system adapter"),
    })
  }

  fn provider_owner(&self, optional: Option<()>) -> Result<Option<&'static str>, Never> {
    let Self { consumer, target } = *self;
    let linux = consumer
      .strip_prefix("console-operating-system-linux")
      .is_some_and(|suffix| matches!(suffix.as_bytes(), [] | [b'-', ..]));

    match (target, consumer, optional) {
      (
        "console-operating-system-files-local",
        "console-browser-renderer"
        | "console-core-byte-sources"
        | "console-core-byte-streams"
        | "console-core-directory-listing"
        | "console-core-external-programs"
        | "console-core-font-database"
        | "console-core-internal-programs"
        | "console-core-places"
        | "console-core-temporary-directories"
        | "console-film-decoding"
        | "console-operating-system-atomic-writes"
        | "console-operating-system-dependency-check"
        | "console-operating-system-kernel-compute"
        | "console-operating-system-unified-extensible-firmware-interface"
        | "console-package-manager-mise",
        _,
      ) => Ok(None),
      ("wayland-scanner", _, None) => Ok(Some("console-wayland with an optional scanner")),
      ("console-operating-system-process-supervision-local", _, _) => Ok((!linux).then_some(
        "a Linux adapter. Hosted callers use console_operating_system::program_lifetime",
      )),
      (
        "console-operating-system-wall-clock-local",
        "console-response-times" | "console-operating-system-error-reporting",
        _,
      ) => Ok(None),
      _ => self.family_owner(linux.then_some(())),
    }
  }

  fn family_owner(&self, linux: Option<()>) -> Result<Option<&'static str>, Never> {
    let Self { target, consumer } = *self;
    let local = target
      .strip_prefix("console-operating-system-")
      .is_some_and(|_| target.ends_with("-local"));
    let native = target.starts_with("wayland-");

    Ok(match (local, native) {
      (true, _) => match (consumer, linux) {
        ("console-operating-system-hosted", _) | (_, Some(())) => None,
        (_, None) => Some("the operating-system facade or its platform provider"),
      },
      (false, true) => (consumer != "console-wayland").then_some("console-wayland"),
      (false, false) => None,
    })
  }
}

const PLATFORM_IMPORTS: &[(&str, &str, Target, bool)] = &[
  (
    "console-operating-system-hosted",
    "console-operating-system-linux",
    Target::Linux,
    true,
  ),
  (
    "console-operating-system-hosted",
    "console-operating-system-linux",
    Target::Other,
    false,
  ),
  (
    "console-session",
    "console-operating-system-linux",
    Target::Linux,
    false,
  ),
  (
    "console-operating-system-linux",
    "console-wayland",
    Target::Other,
    true,
  ),
  (
    "console-application-browser",
    "console-operating-system-process-supervision-local",
    Target::Linux,
    false,
  ),
  (
    "console-operating-system-linux-camera",
    "console-operating-system-process-supervision-local",
    Target::Linux,
    true,
  ),
  (
    "console-compositor",
    "console-wayland",
    Target::Linux,
    false,
  ),
  (
    "console-status-bar",
    "console-operating-system-wall-clock-local",
    Target::Linux,
    false,
  ),
  (
    "console-application-books",
    "console-operating-system-processor-budget-local",
    Target::Linux,
    false,
  ),
  (
    "console-operating-system-hosted",
    "console-operating-system-calendar-local",
    Target::Other,
    true,
  ),
  ("console-wayland", "wayland-scanner", Target::Other, true),
  (
    "console-operating-system-linux",
    "wayland-client",
    Target::Linux,
    false,
  ),
  (
    "console-operating-system-compute",
    "rustix",
    Target::Linux,
    false,
  ),
  (
    "console-operating-system-descriptors",
    "rustix",
    Target::Other,
    true,
  ),
];

#[test]
fn platform_imports_require_the_correct_owner_and_target() {
  for &(owner, target, linux, allowed) in PLATFORM_IMPORTS {
    let mut violations = BTreeSet::new();
    let import = Import {
      consumer: owner,
      target,
    };
    let Ok(()) = import.check_platform(linux, DependencyKind::Normal, Some(()), &mut violations);
    assert_eq!(violations.is_empty(), allowed, "{owner} -> {target}");
  }
}

fn cyclic_packages(
  dependencies: &BTreeMap<String, BTreeSet<String>>,
) -> Result<BTreeSet<&str>, Never> {
  let mut reachable: BTreeMap<&str, BTreeSet<&str>> = dependencies
    .iter()
    .map(|(name, targets)| (name.as_str(), targets.iter().map(String::as_str).collect()))
    .collect();

  for via in dependencies.keys().map(String::as_str) {
    let further = match reachable.remove(via) {
      Some(targets) => targets,
      None => continue,
    };

    for targets in reachable
      .values_mut()
      .reject(|targets| !targets.contains(via))
    {
      targets.extend(&further);
    }

    let _ = reachable.insert(via, further);
  }

  Ok(
    reachable
      .into_iter()
      .reject(|(name, targets)| !targets.contains(name))
      .map(|(name, _)| name)
      .collect(),
  )
}

struct Import<'a> {
  consumer: &'a str,
  target: &'a str,
}

impl Import<'_> {
  fn check(self, violations: &mut BTreeSet<String>) -> Result<(), Never> {
    for &(component, facade) in CRATE_FACADES {
      let Ok(()) = note_bypass(&self, Family { component, facade }, violations);
    }

    Ok(())
  }
}

#[derive(Clone, Copy)]
enum Target {
  Linux,
  Other,
}

fn linux_condition(dependency: &cargo_metadata::Dependency) -> Result<Target, Never> {
  Ok(
    match dependency
      .target
      .as_ref()
      .map(ToString::to_string)
      .as_deref()
    {
      Some("cfg(target_os = \"linux\")") => Target::Linux,
      Some(_) | None => Target::Other,
    },
  )
}

#[derive(Clone, Copy)]
struct Family<'a> {
  component: &'a str,
  facade: &'a str,
}

fn note_bypass(
  import: &Import<'_>,
  family: Family<'_>,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  let Import { consumer, target } = import;
  let Family { facade, component } = family;
  violations.extend(
    target
      .strip_prefix(component)
      .reject(|_| *consumer == facade)
      .reject(|_| consumer.starts_with(component))
      .map(|_| format!("{consumer} depends on {target}. Use {facade}.")),
  );

  Ok(())
}

fn check_homes(
  packages: &BTreeSet<String>,
  declarations: &[(&str, &str)],
  families: &[(&str, &str)],
) -> Result<BTreeSet<String>, Never> {
  let mut violations = BTreeSet::new();
  let mut homes = BTreeSet::new();
  let mut intents = BTreeMap::new();

  for &(home, intent) in declarations {
    let mut walk = HomeWalk {
      packages,
      homes: &mut homes,
      intents: &mut intents,
      violations: &mut violations,
    };
    let Ok(()) = note_declaration(&mut walk, (home, intent));
  }

  for &(component, facade) in families {
    let Ok(()) = note_family(&homes, &mut violations, Family { component, facade });
  }

  for package in packages {
    let Ok(()) = note_package_home(&homes, families, &mut violations, package);
  }

  Ok(violations)
}

struct HomeWalk<'a, 'b> {
  packages: &'b BTreeSet<String>,
  homes: &'b mut BTreeSet<&'a str>,
  intents: &'b mut BTreeMap<String, &'a str>,
  violations: &'b mut BTreeSet<String>,
}

fn note_declaration<'a>(
  walk: &mut HomeWalk<'a, '_>,
  (home, intent): (&'a str, &str),
) -> Result<(), Never> {
  match (
    walk.packages.contains(home),
    walk.homes.insert(home),
    intent.trim(),
  ) {
    (false, _, _) => {
      let _ = walk.violations.insert(format!("Remove absent home {home}"));
    }
    (true, false, _) => {
      let _ = walk
        .violations
        .insert(format!("{home} has multiple declarations"));
    }
    (true, true, "") => {
      let _ = walk
        .violations
        .insert(format!("Describe the responsibility of {home}"));
    }
    (true, true, purpose) => {
      let Ok(()) = note_intent(walk.intents, walk.violations, (home, purpose));
    }
  }

  Ok(())
}

fn note_intent<'a>(
  intents: &mut BTreeMap<String, &'a str>,
  violations: &mut BTreeSet<String>,
  (home, purpose): (&'a str, &str),
) -> Result<(), Never> {
  match intents.insert(purpose.to_lowercase(), home) {
    Some(other) => {
      let _ = violations.insert(format!("{home} and {other} both claim {purpose}"));
    }
    None => {}
  }

  Ok(())
}

fn note_family(
  homes: &BTreeSet<&str>,
  violations: &mut BTreeSet<String>,
  Family { component, facade }: Family<'_>,
) -> Result<(), Never> {
  violations.extend(
    (!homes.contains(facade)).then(|| format!("{component} has undeclared home {facade}")),
  );

  Ok(())
}

fn note_package_home(
  homes: &BTreeSet<&str>,
  families: &[(&str, &str)],
  violations: &mut BTreeSet<String>,
  package: &str,
) -> Result<(), Never> {
  let owners: Vec<_> = families
    .iter()
    .reject(|(component, _)| !package.starts_with(component))
    .map(|(_, facade)| facade)
    .collect();

  match (homes.contains(package), owners.as_slice()) {
    (true, []) | (false, [_]) => {}
    (false, []) => {
      let _ = violations.insert(format!("{package} has no responsibility. Assign it to CRATE_FACADES or declare its intent in homes.json."));
    }
    (true, [..]) | (false, [_, _, ..]) => {
      let _ = violations.insert(format!(
        "{package} has multiple homes. Check homes.json and {owners:?}"
      ));
    }
  }

  Ok(())
}

fn inventory(root: &Path) -> Result<Inventory, Failure> {
  let mut found = Inventory::default();
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let Ok(()) = found.inspect(&workspace);

  for directory in [root.join("crates"), root.join("forks"), root.join("tools")] {
    inventory_directory(&mut found, &directory)?;
  }

  Ok(found)
}

fn inventory_directory(found: &mut Inventory, directory: &Path) -> Result<(), Failure> {
  let Ok(entries) = LocalDirectories::run(recursive(directory, |path| {
    match path.file_name().and_then(|name| name.to_str()) {
      Some("target" | "_build" | ".git" | "node_modules") => Descend::Past,
      Some(_) | None => Descend::Into,
    }
  }));

  for entry in entries {
    let item = entry?;
    inventory_manifest(found, item)?;
  }

  Ok(())
}

fn inventory_manifest(found: &mut Inventory, manifest: PathBuf) -> Result<(), Failure> {
  let unread = Some(manifest)
    .reject(|path| !path.ends_with("Cargo.toml"))
    .reject(|path| found.manifests.contains(path));

  match unread {
    Some(path) => {
      let standalone = MetadataCommand::new()
        .manifest_path(path)
        .no_deps()
        .exec()?;
      let Ok(()) = found.inspect(&standalone);
      Ok(())
    }
    None => Ok(()),
  }
}

#[test]
fn local_crates_have_no_dependency_cycles() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  let Ok(cyclic) = cyclic_packages(&found.dependencies);
  assert!(
    cyclic.is_empty(),
    "local dependency cycles involve {cyclic:#?}"
  );

  Ok(())
}

#[test]
fn component_crates_are_imported_through_their_facades() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  assert!(found.violations.is_empty(), "{:#?}", found.violations);

  Ok(())
}

#[test]
fn only_platform_owners_import_native_providers() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  assert!(
    found.platform_violations.is_empty(),
    "{:#?}",
    found.platform_violations
  );

  Ok(())
}

#[test]
fn packages_have_a_single_declared_responsibility() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  let declarations: Vec<(&str, &str)> = serde_json::from_str(include_str!("homes.json"))?;
  let Ok(violations) = check_homes(&found.packages, &declarations, CRATE_FACADES);

  assert!(violations.is_empty(), "{violations:#?}");

  Ok(())
}

#[test]
fn cycles_include_self_dependencies_and_exclude_downstream_consumers() {
  let dependencies = BTreeMap::from([
    (String::from("a"), BTreeSet::from([String::from("b")])),
    (String::from("b"), BTreeSet::from([String::from("a")])),
    (String::from("self"), BTreeSet::from([String::from("self")])),
    (
      String::from("consumer"),
      BTreeSet::from([String::from("a")]),
    ),
  ]);
  let Ok(cyclic) = cyclic_packages(&dependencies);

  assert_eq!(cyclic, BTreeSet::from(["a", "b", "self"]));
}

#[test]
fn a_package_cannot_claim_two_homes_or_escape_classification() -> Result<(), Failure> {
  let packages =
    BTreeSet::from(["net", "net-stream", "net-stream-reader", "new"].map(String::from));
  let Ok(found) = check_homes(
    &packages,
    &[("net", "Send packets"), ("net-stream", "Open a stream")],
    &[("net-", "net"), ("net-stream-", "net-stream")],
  );

  assert!(
    found
      .iter()
      .any(|issue| issue.starts_with("new has no responsibility"))
  );
  assert!(
    found
      .iter()
      .any(|issue| issue.starts_with("net-stream has multiple homes"))
  );
  assert!(
    found
      .iter()
      .any(|issue| issue.starts_with("net-stream-reader has multiple homes"))
  );

  Ok(())
}

#[test]
fn responsibilities_need_a_unique_intent_and_a_real_home() -> Result<(), Failure> {
  let packages = BTreeSet::from(["net", "other", "empty"].map(String::from));
  let Ok(found) = check_homes(
    &packages,
    &[
      ("net", "Send packets"),
      ("net", "Read packets"),
      ("other", " send packets "),
      ("empty", " "),
      ("stale", "Wait"),
    ],
    &[("private-", "missing")],
  );

  assert_eq!(
    found,
    BTreeSet::from(
      [
        "net has multiple declarations",
        "other and net both claim send packets",
        "Describe the responsibility of empty",
        "Remove absent home stale",
        "private- has undeclared home missing",
      ]
      .map(String::from)
    )
  );

  Ok(())
}

#[test]
fn networking_implementations_are_private_to_networking() -> Result<(), Failure> {
  let mut found = BTreeSet::new();
  let Ok(()) = Import {
    consumer: "console-core-networking",
    target: "console-core-networking-stream",
  }
  .check(&mut found);
  let Ok(()) = Import {
    consumer: "console-core-networking-stream",
    target: "console-core-networking-packet",
  }
  .check(&mut found);
  let Ok(()) = Import {
    consumer: "console-network-service",
    target: "console-core-networking",
  }
  .check(&mut found);
  assert!(found.is_empty());

  let Ok(()) = Import {
    consumer: "console-network-service",
    target: "console-core-networking-stream",
  }
  .check(&mut found);
  assert_eq!(
    found,
    BTreeSet::from([String::from(
      "console-network-service depends on console-core-networking-stream. Use console-core-networking."
    )])
  );

  Ok(())
}

#[test]
fn applications_and_clients_do_not_link_resident_hosts() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let hosts: BTreeSet<_> = workspace
    .workspace_packages()
    .into_iter()
    .reject(|package| {
      ["-service", "-agent"]
        .into_iter()
        .all(|ending| !package.name.ends_with(ending))
    })
    .flat_map(|package| {
      package
        .targets
        .iter()
        .flat_map(move |target| target.is_bin().then_some(package.name.as_str()))
    })
    .collect();
  let mut violations = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let Ok(()) = check_links(package, &hosts, &mut violations);
  }

  assert!(violations.is_empty(), "{violations:#?}");
  Ok(())
}

fn check_links(
  package: &cargo_metadata::Package,
  hosts: &BTreeSet<&str>,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  let name = package.name.as_str();
  let linked = package.dependencies.iter().reject(|dependency| {
    matches!(
      dependency.kind,
      DependencyKind::Development | DependencyKind::Unknown
    )
  });

  for dependency in linked {
    let target = dependency.name.as_str();

    match (hosts.contains(target), target, name) {
      (true, _, _) => {
        let _ = violations.insert(format!(
          "{name} links the resident {target}. Use its client."
        ));
      }
      (false, _, "console-panel-service") => {}
      (false, "console-application-books" | "console-application-music", _) => {
        let _ = violations.insert(format!("{name} imports shared behavior through {target}"));
      }
      (false, _, _) => {}
    }
  }

  Ok(())
}

fn native_operation(provider: &str) -> Result<&str, Never> {
  Ok(match provider {
    "gio" => "document-handlers",
    "systemd" => "process-groups",
    "vulkan" => "pixel-buffers",
    other => other,
  })
}

#[test]
fn the_consoleos_facade_covers_each_linux_provider() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  let facade = "console-operating-system-consoleos";
  let providers = found
    .dependencies
    .get(facade)
    .ok_or("missing native facade")?;

  let linux = found
    .packages
    .iter()
    .flat_map(|name| name.strip_prefix("console-operating-system-linux-"));

  for provider in linux {
    let Ok(operation) = native_operation(provider);
    let native = format!("{facade}-{operation}");
    assert!(
      providers.contains(&native),
      "missing {native} for console-operating-system-linux-{provider}"
    );
  }

  Ok(())
}
