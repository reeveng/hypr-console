//! A public package owns a responsibility. Its components share that home.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cargo_metadata::{Metadata, MetadataCommand};
use console_core_directory_listing::{Descend, LocalDirectories, recursive};
use console_core_never::Never;

use super::{Failure, Membership};

const CRATE_FACADES: &[(&str, &str)] = &[
  ("console-browser-renderer-", "console-browser-renderer"),
  ("console-compositor-", "console-compositor"),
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
    "console-operating-system-linux-",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-unix-",
    "console-operating-system-unix",
  ),
  (
    "console-operating-system-calendar-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-battery-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-file-watching-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-process-supervision-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-wall-clock-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-processor-budget-linux",
    "console-operating-system-linux",
  ),
  (
    "console-operating-system-processor-budget-standard-library",
    "console-operating-system-processor-budget-local",
  ),
  (
    "console-operating-system-wall-clock-standard-library",
    "console-operating-system-wall-clock-local",
  ),
  (
    "console-core-single-instruction-multiple-data-",
    "console-core-single-instruction-multiple-data",
  ),
];

const LINUX_TARGET_ROUTES: &[(&str, &str)] = &[
  (
    "console-operating-system-battery-local",
    "console-operating-system-battery-linux",
  ),
  (
    "console-operating-system-linux-resource-usage",
    "console-operating-system-battery-linux",
  ),
  (
    "console-operating-system-calendar-local",
    "console-operating-system-calendar-linux",
  ),
  (
    "console-operating-system-file-watching-linux",
    "console-operating-system-linux-interprocess-communication",
  ),
  (
    "console-operating-system-file-watching-local",
    "console-operating-system-file-watching-linux",
  ),
  (
    "console-operating-system-process-supervision-linux",
    "console-operating-system-linux-interprocess-communication",
  ),
  (
    "console-operating-system-process-supervision-local",
    "console-operating-system-process-supervision-linux",
  ),
  (
    "console-operating-system-processor-budget-local",
    "console-operating-system-processor-budget-linux",
  ),
  (
    "console-operating-system-wall-clock-local",
    "console-operating-system-wall-clock-linux",
  ),
];

#[derive(Default)]
struct Inventory {
  manifests: BTreeSet<PathBuf>,
  packages: BTreeSet<String>,
  violations: BTreeSet<String>,
}

impl Inventory {
  fn inspect(&mut self, workspace: &Metadata) -> Result<(), Never> {
    for package in workspace.workspace_packages() {
      let manifest = package.manifest_path.clone().into_std_path_buf();

      match Membership::from(self.manifests.insert(manifest)) {
        Membership::Excluded => continue,
        Membership::Included => {}
      }

      let consumer = package.name.as_str();

      match Membership::from(self.packages.insert(consumer.to_owned())) {
        Membership::Excluded => {
          let _ = self
            .violations
            .insert(format!("Multiple manifests claim {consumer}"));
        }
        Membership::Included => {}
      }

      for dependency in &package.dependencies {
        let target = dependency.name.as_str();
        let selected_for_linux = LINUX_TARGET_ROUTES.contains(&(consumer, target))
          && dependency
            .target
            .as_ref()
            .is_some_and(|condition| condition.to_string() == "cfg(target_os = \"linux\")");

        match Membership::from(selected_for_linux) {
          Membership::Included => {}
          Membership::Excluded => {
            let Ok(()) = Import { consumer, target }.check(&mut self.violations);
          }
        }
      }
    }

    Ok(())
  }
}

struct Import<'a> {
  consumer: &'a str,
  target: &'a str,
}

impl Import<'_> {
  fn check(self, violations: &mut BTreeSet<String>) -> Result<(), Never> {
    let Self { consumer, target } = self;

    for &(component, facade) in CRATE_FACADES {
      let bypass =
        target.starts_with(component) && consumer != facade && !consumer.starts_with(component);

      match Membership::from(bypass) {
        Membership::Included => {
          let _ = violations.insert(format!("{consumer} depends on {target}. Use {facade}."));
        }
        Membership::Excluded => {}
      }
    }

    Ok(())
  }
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
    match (packages.contains(home), homes.insert(home), intent.trim()) {
      (false, _, _) => {
        let _ = violations.insert(format!("Remove absent home {home}"));
      }
      (true, false, _) => {
        let _ = violations.insert(format!("{home} has multiple declarations"));
      }
      (true, true, "") => {
        let _ = violations.insert(format!("Describe the responsibility of {home}"));
      }
      (true, true, purpose) => match intents.insert(purpose.to_lowercase(), home) {
        Some(other) => {
          let _ = violations.insert(format!("{home} and {other} both claim {purpose}"));
        }
        None => {}
      },
    }
  }

  for &(component, facade) in families {
    match Membership::from(homes.contains(facade)) {
      Membership::Excluded => {
        let _ = violations.insert(format!("{component} has undeclared home {facade}"));
      }
      Membership::Included => {}
    }
  }

  for package in packages {
    let owners: Vec<_> = families
      .iter()
      .filter(|(component, _)| package.starts_with(component))
      .map(|(_, facade)| facade)
      .collect();

    match (homes.contains(package.as_str()), owners.as_slice()) {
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
  }

  Ok(violations)
}

fn inventory(root: &Path) -> Result<Inventory, Failure> {
  let mut found = Inventory::default();
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let Ok(()) = found.inspect(&workspace);

  for directory in [root.join("crates"), root.join("forks"), root.join("tools")] {
    let Ok(entries) = LocalDirectories::run(recursive(&directory, |path| {
      match path.file_name().and_then(|name| name.to_str()) {
        Some("target" | "_build" | ".git" | "node_modules") => Descend::Past,
        Some(_) | None => Descend::Into,
      }
    }));

    'manifests: for entry in entries {
      let manifest = entry?;

      match Membership::from(
        manifest.ends_with("Cargo.toml") && !found.manifests.contains(&manifest),
      ) {
        Membership::Excluded => continue 'manifests,
        Membership::Included => {}
      }

      let standalone = MetadataCommand::new()
        .manifest_path(&manifest)
        .no_deps()
        .exec()?;
      let Ok(()) = found.inspect(&standalone);
    }
  }

  Ok(found)
}

#[test]
fn component_crates_are_imported_through_their_facades() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let found = inventory(&root)?;
  let declarations: Vec<(&str, &str)> = serde_json::from_str(include_str!("homes.json"))?;
  let Ok(violations) = check_homes(&found.packages, &declarations, CRATE_FACADES);

  assert!(violations.is_empty(), "{violations:#?}");
  assert!(found.violations.is_empty(), "{:#?}", found.violations);

  Ok(())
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
