//! Ownership of platform-specific Cargo dependencies.

use console_device_external_programs::ExternalCommand as _;
use std::collections::BTreeSet;

use cargo_metadata::{Dependency, MetadataCommand, Package};
use console_core_computer_concepts::Membership;
use console_core_never::Never;
use console_repository::sources::PlatformRole;

type Failure = Box<dyn std::error::Error>;

const LINUX_KMS_PACKAGES: &[&str] = &[
  "cfg_aliases",
  "drm",
  "drm-ffi",
  "drm-fourcc",
  "drm-sys",
  "libseat",
  "libseat-sys",
  "linux-raw-sys",
  "nix",
];

#[test]
fn only_the_linux_display_adapter_declares_kms_packages() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let mut violations = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let Ok(()) = note_package(package, &mut violations);
  }

  assert!(violations.is_empty(), "{violations:#?}");

  Ok(())
}

fn note_package(package: &Package, violations: &mut BTreeSet<String>) -> Result<(), Never> {
  let name = package.name.as_str();

  for dependency in &package.dependencies {
    let Ok(()) = note_dependency(name, dependency, violations);
  }

  Ok(())
}

fn note_dependency(
  name: &str,
  dependency: &Dependency,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  let target = dependency.name.as_str();

  match (
    LINUX_KMS_PACKAGES.contains(&target),
    name,
    dependency.optional,
  ) {
    (false, _, _) | (true, "console-operating-system-linux-display", true) => {}
    (true, "console-operating-system-linux-display", false) => {
      let _ = violations.insert(format!("{target} must be optional in {name}"));
    }
    (true, _, _) => {
      let _ = violations.insert(format!(
        "{name} declares {target}. Use console-operating-system-linux."
      ));
    }
  }

  Ok(())
}

#[test]
fn only_the_linux_vulkan_adapter_declares_ash() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let users: BTreeSet<&str> = workspace
    .workspace_packages()
    .into_iter()
    .flat_map(|package| {
      package
        .dependencies
        .iter()
        .flat_map(|dependency| match dependency.name.as_str() {
          "ash" => Some(package.name.as_str()),
          _ => None,
        })
    })
    .collect();

  assert_eq!(
    users,
    BTreeSet::from(["console-operating-system-linux-vulkan"])
  );

  Ok(())
}

#[test]
fn portable_files_depend_only_on_target_independent_core_crates() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let files = workspace
    .workspace_packages()
    .into_iter()
    .find(|package| package.name.as_str() == "console-operating-system-files")
    .ok_or("missing portable files crate")?;

  for dependency in &files.dependencies {
    assert_eq!(dependency.target, None, "{}", dependency.name);
    assert!(
      dependency.name.starts_with("console-core-"),
      "{}",
      dependency.name
    );
  }

  Ok(())
}

#[test]
fn the_hosted_file_selector_picks_only_the_matching_providers() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let selector = workspace
    .workspace_packages()
    .into_iter()
    .find(|package| package.name.as_str() == "console-operating-system-files-local")
    .ok_or("missing hosted file selector")?;
  let providers: BTreeSet<_> = selector
    .dependencies
    .iter()
    .flat_map(|dependency| {
      let name = dependency.name.as_str();
      let service = name.strip_prefix("console-operating-system-")?;
      let platform = service.strip_suffix("-files")?;
      Some((
        platform,
        dependency.target.as_ref().map(ToString::to_string),
      ))
    })
    .collect();

  assert_eq!(
    providers,
    BTreeSet::from([
      ("linux", Some(String::from("cfg(target_os = \"linux\")"))),
      (
        "macos",
        Some(String::from("cfg(target_vendor = \"apple\")"))
      ),
      ("unix", Some(String::from("cfg(unix)"))),
      ("windows", Some(String::from("cfg(windows)"))),
    ])
  );
  Ok(())
}

#[test]
fn operating_system_dependencies_belong_to_adapters() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let mut violations = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let Ok(role) = PlatformRole::of(package.name.as_str());

    for dependency in &package.dependencies {
      let target = dependency.target.as_ref().map(ToString::to_string);
      let Ok(provider) = provider_violation(package, dependency, target.as_deref());
      let Ok(predicate) = predicate_violation(role, target.as_deref());
      violations.extend(provider);
      violations.extend(
        predicate
          .map(|condition| format!("{} -> {} under {condition}", package.name, dependency.name)),
      );
    }
  }

  assert!(violations.is_empty(), "{violations:#?}");
  Ok(())
}

fn provider_violation(
  package: &Package,
  dependency: &Dependency,
  target: Option<&str>,
) -> Result<Option<String>, Never> {
  let expected = match dependency.name.as_str() {
    "console-operating-system-linux" => r#"cfg(target_os = "linux")"#,
    "console-operating-system-macos" => r#"cfg(target_os = "macos")"#,
    "console-operating-system-windows" => "cfg(windows)",
    _ => return Ok(None),
  };
  let actual = (package.name.as_str(), target);
  let required = ("console-operating-system-hosted", Some(expected));

  Ok((actual != required).then(|| format!(
    "{} must be selected by console-operating-system-hosted under {expected}, found {} under {target:?}",
    dependency.name, package.name
  )))
}

fn predicate_violation(role: PlatformRole, target: Option<&str>) -> Result<Option<&str>, Never> {
  let predicate = match target {
    Some(condition) => condition,
    None => return Ok(None),
  };
  let forbidden = match predicate.strip_prefix("cfg(") {
    Some(expression) => expression
      .split(|c: char| !matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-'))
      .any(|key| matches!(role.permits(key), Ok(None))),
    None => role == PlatformRole::Independent,
  };

  Ok(forbidden.then_some(predicate))
}

struct RuntimeTarget {
  package: &'static str,
  target: &'static str,
}

/// Resolve one package in isolation so other workspace members cannot enable extra features.
fn runtime_tree(runtime: RuntimeTarget) -> Result<String, Failure> {
  let RuntimeTarget { package, target } = runtime;
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let Ok(mut cargo) = console_device_external_programs::Program::Cargo.command();
  let output = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    cargo.current_dir(root).args([
      "tree",
      "--locked",
      "--offline",
      "--package",
      package,
      "--target",
      target,
      "--all-features",
      "--edges",
      "normal",
      "--prefix",
      "none",
      "--format",
      "{p}",
    ]),
  )?;

  tree_output(runtime, output)
}

fn runtime_packages(runtime: RuntimeTarget) -> Result<BTreeSet<String>, Failure> {
  let RuntimeTarget { package, target } = runtime;
  let tree = runtime_tree(runtime)?;
  let packages: BTreeSet<_> = tree
    .lines()
    .flat_map(|line| line.split_whitespace().next())
    .map(String::from)
    .collect();

  match Membership::from(packages.contains(package)) {
    Membership::Included => Ok(packages),
    Membership::Excluded => Err(Box::from(format!("missing root {package} on {target}"))),
  }
}

#[test]
fn shared_contracts_and_device_providers_do_not_require_cargo_features() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let packages = workspace.workspace_packages();
  for name in [
    "console-core-battery",
    "console-core-content-types",
    "console-core-concurrency",
    "console-core-concurrency-actors",
    "console-core-display-modes",
    "console-core-effect",
    "console-core-effect-hosted",
    "console-core-event-delivery",
    "console-core-geography",
    "console-core-resource-usage",
    "console-core-task-scheduling",
    "console-core-waiting",
    "console-bus-freedesktop",
    "console-deployment-heartbeat",
    "console-input-home-screen",
    "console-operating-system-linux-processor-boost",
    "console-operating-system-sleep-inhibition",
    "console-operating-system-waiting",
    "console-operating-system-workers",
    "console-program-contract",
    "console-program-executables",
    "console-program-runtime",
    "console-session-contract",
    "console-session-restore",
    "console-session-restore-service",
  ]
  .into_iter()
  .chain(packages.iter().flat_map(|package| {
    let name = package.name.as_str();
    name.starts_with("console-device-").then_some(name)
  })) {
    let package = packages
      .iter()
      .find(|package| package.name.as_str() == name)
      .ok_or_else(|| format!("missing package {name}"))?;
    assert!(
      package.features.is_empty(),
      "{name} declares {:?}",
      package.features
    );
  }
  Ok(())
}

#[test]
fn general_settings_reads_generations_without_installation_dependencies() -> Result<(), Failure> {
  let packages = runtime_packages(RuntimeTarget {
    package: "console-application-settings-general",
    target: "all",
  })?;
  packages
    .get("console-manifest-records")
    .ok_or("General Settings must read generations through console-manifest-records")?;

  for installer in [
    "console-manifest-engine",
    "console-operating-system-limine-boot-entries",
    "console-package-manager",
    "console-package-manager-nix",
    "console-package-manager-pacman",
  ] {
    assert_eq!(packages.get(installer), None, "{installer} reached General Settings");
  }

  Ok(())
}

#[test]
fn consoleos_uses_native_events_without_the_device_relay_or_broadcast_queues()
-> Result<(), Failure> {
  let packages = runtime_packages(RuntimeTarget {
    package: "console-operating-system-consoleos",
    target: "x86_64-unknown-uefi",
  })?;
  assert!(packages.contains("console-operating-system-consoleos-events"));
  for hosted in [
    "console-bus-freedesktop",
    "console-device-events-client",
    "console-device-events-service",
    "console-device-events-transport",
    "console-operating-system-linux-events",
    "console-device-events-wire",
    "console-core-event-delivery",
    "console-core-effect-hosted",
    "console-core-concurrency-actors",
    "console-operating-system-workers",
  ] {
    assert!(!packages.contains(hosted), "{hosted} reached ConsoleOS");
  }
  Ok(())
}

fn tree_output(runtime: RuntimeTarget, output: std::process::Output) -> Result<String, Failure> {
  let RuntimeTarget { package, target } = runtime;

  match output.status.code() {
    Some(0) => {
      let tree = String::from_utf8(output.stdout)?;
      Ok(tree)
    }
    Some(_) | None => {
      let diagnostics = String::from_utf8(output.stderr)?;
      Err(Box::from(format!(
        "cargo tree for {package} on {target} failed with {}. {diagnostics}",
        output.status
      )))
    }
  }
}

#[doc = "Check direct and transitive dependencies, including optional device code. Removing a dependency shrinks the trusted base."]
#[test]
fn kernel_runtime_dependencies_require_review() -> Result<(), Failure> {
  let reviewed = BTreeSet::from([
    "console-core-application-programming-interface-compatibility",
    "console-core-arithmetic",
    "console-core-bitmap-font",
    "console-core-bytes",
    "console-core-checksums",
    "console-core-computer-concepts",
    "console-core-computer-concepts-bit",
    "console-core-computer-concepts-byte",
    "console-core-failures",
    "console-core-geometry",
    "console-core-geometry-circle",
    "console-core-geometry-line",
    "console-core-geometry-point",
    "console-core-geometry-rectangle",
    "console-core-geometry-size",
    "console-core-geometry-transform",
    "console-core-geometry-triangle",
    "console-core-geometry-vector",
    "console-core-iteration",
    "console-core-never",
    "console-core-number-conversion",
    "console-core-operation-slots",
    "console-core-screen-orientation",
    "console-core-state-machine",
    "console-core-state-machine-admission",
    "console-core-state-machine-assignment",
    "console-core-state-machine-batch",
    "console-core-state-machine-bounded",
    "console-core-state-machine-checkpoint",
    "console-core-state-machine-confirmed",
    "console-core-state-machine-contract",
    "console-core-state-machine-control",
    "console-core-state-machine-deadline",
    "console-core-state-machine-distinct",
    "console-core-state-machine-feed",
    "console-core-state-machine-handoff",
    "console-core-state-machine-join",
    "console-core-state-machine-latest",
    "console-core-state-machine-observation",
    "console-core-state-machine-pair",
    "console-core-state-machine-pausable",
    "console-core-state-machine-process",
    "console-core-state-machine-prompt",
    "console-core-state-machine-refresh",
    "console-core-state-machine-registration",
    "console-core-state-machine-sequence",
    "console-core-state-machine-single-flight",
    "console-core-state-machine-startup",
    "console-core-time",
    "console-core-universally-unique-identifiers",
    "console-kernel",
    "console-kernel-handles",
    "console-kernel-paravirtual-devices",
  ]);
  let packages = runtime_packages(RuntimeTarget {
    package: "console-kernel",
    target: "all",
  })?;

  for package in packages {
    assert!(
      reviewed.contains(package.as_str()),
      "Review why {package} must run with kernel authority. See os_design.md."
    );
  }

  Ok(())
}

#[test]
fn firmware_excludes_hosted_content_and_protocol_providers() -> Result<(), Failure> {
  let packages = runtime_packages(RuntimeTarget {
    package: "console-operating-system-unified-extensible-firmware-interface",
    target: "x86_64-unknown-uefi",
  })?;

  for package in packages {
    for family in [
      "console-bluetooth-",
      "console-browser-",
      "console-core-aomedia-video-",
      "console-core-joint-photographic-experts-group-",
      "console-core-portable-document-",
      "console-core-uniform-resource-locators",
      "console-core-video-decoding",
      "console-core-web-engine",
      "console-hypertext-transfer-",
      "console-operating-system-consoleos-hypertext-transfer",
    ] {
      assert!(!package.starts_with(family), "{package} reached firmware");
    }
  }

  Ok(())
}
