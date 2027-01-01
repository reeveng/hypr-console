//! First-party dependency tiers and the grants for privileged adapters.

use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::{Dependency, DependencyKind, MetadataCommand, Package};
use console_core_never::Never;

use super::Failure;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tier {
  Portable,
  Shared,
  PrivilegedAdapter,
  Application,
  Tool,
}

const RAW_INPUT: &[&str] = &[
  "console-compositor-wayland-native",
  "console-compositor-wayland-service",
  "console-input-controller",
  "console-input-focus",
  "console-input-gamepad",
  "console-input-touchscreen",
  "console-login-greeter",
  "console-application-recovery",
];

const BOOT_SELECTION: &[&str] = &[
  "console-deployment-device",
  "console-manifest-engine",
  "console-application-recovery",
];

const PROCESS_LAUNCH: &[&str] = &[
  "console-application-books",
  "console-application-browser",
  "console-application-calendar",
  "console-application-camera",
  "console-application-downloads",
  "console-application-files",
  "console-application-habits",
  "console-application-music",
  "console-application-screenshot",
  "console-application-settings",
  "console-application-settings-battery",
  "console-application-settings-general",
  "console-application-settings-language",
  "console-application-settings-network",
  "console-application-settings-security",
  "console-application-settings-sound",
  "console-application-settings-theme",
  "console-application-settings-wallpaper",
  "console-application-setup",
  "console-application-software-store",
  "console-device-applications",
  "console-development-architecture",
  "console-operating-system-sleep-inhibition",
  "console-browser-renderer-chromium",
  "console-bus-freedesktop",
  "console-input-button-guide",
  "console-compositor",
  "console-compositor-wayland-service",
  "console-compositor-xwayland",
  "console-application-control-center",
  "console-device-default-applications",
  "console-development-tasks",
  "console-deployment-device",
  "console-deployment-device-name",
  "console-device-events-service",
  "console-input-controller",
  "console-input-dictation",
  "console-input-gamepad",
  "console-input-mapping",
  "console-application-lock-screen",
  "console-login-window",
  "console-manifest-engine",
  "console-manifest-migrations",
  "console-manifest-publish",
  "console-music-playback",
  "console-night-light-service",
  "console-notifications-commands",
  "console-notifications-client",
  "console-operating-system-audio",
  "console-operating-system-dependency-check",
  "console-operating-system-error-upload",
  "console-operating-system-linux",
  "console-operating-system-linux-background-job",
  "console-operating-system-linux-calendar",
  "console-operating-system-linux-camera",
  "console-operating-system-linux-compute",
  "console-operating-system-linux-gio",
  "console-operating-system-linux-hypertext-transfer",
  "console-operating-system-linux-login",
  "console-operating-system-linux-notifications",
  "console-operating-system-linux-processes",
  "console-operating-system-linux-program-runtime",
  "console-operating-system-linux-real-time-communication",
  "console-operating-system-linux-resource-usage",
  "console-operating-system-linux-screen-capture",
  "console-operating-system-linux-systemd",
  "console-operating-system-macos",
  "console-operating-system-palette",
  "console-operating-system-windows",
  "console-package-manager",
  "console-package-manager-flatpak",
  "console-package-manager-mise",
  "console-package-manager-nix",
  "console-package-manager-pacman",
  "console-panel-service",
  "console-panel-user-interface",
  "console-media-pictures",
  "console-program-runtime",
  "console-application-recovery",
  "console-development-rename",
  "console-repository",
  "console-program-response-times",
  "console-session-restore",
  "console-session-restore-service",
  "console-deployment-heartbeat",
  "console-session",
  "console-session-cachyos",
  "console-application-status-bar",
  "console-device-stream-privacy-service",
  "console-device-syncthing-folders",
  "console-test-checks",
  "console-test-desktop",
  "console-test-stages",
  "console-development-vocabulary",
  "console-wallpaper",
  "console-weather-client",
];

#[must_use]
fn tier(package: &Package) -> Result<Tier, Never> {
  let name = package.name.as_str();

  let Ok(named) = named_tier(name);

  match named {
    Named::Privileged => Ok(Tier::PrivilegedAdapter),
    Named::Tool => Ok(Tier::Tool),
    Named::Other => portable_tier(package, name),
  }
}

enum Named {
  Privileged,
  Tool,
  Other,
}

fn named_tier(name: &str) -> Result<Named, Never> {
  match name {
    "console-compositor-wayland-native"
    | "console-compositor-wayland-service"
    | "console-compositor-xwayland"
    | "console-operating-system-standard-library-processor-budget"
    | "console-operating-system-standard-library-wall-clock"
    | "console-operating-system-descriptors"
    | "console-operating-system-atomic-writes"
    | "console-operating-system-signals"
    | "console-operating-system-unix"
    | "console-operating-system"
    | "console-operating-system-hosted"
    | "console-operating-system-linux-wayland"
    | "console-device-external-programs"
    | "console-operating-system-limine-boot-entries" => Ok(Named::Privileged),
    "console-development-architecture"
    | "console-development-architecture-metadata"
    | "console-development-rename"
    | "console-development-tasks"
    | "console-development-vocabulary" => Ok(Named::Tool),
    _ => Ok(
      name
        .strip_prefix("console-operating-system-linux")
        .or_else(|| name.strip_prefix("console-operating-system-consoleos"))
        .map_or(Named::Other, |_| Named::Privileged),
    ),
  }
}

fn portable_tier(package: &Package, name: &str) -> Result<Tier, Never> {
  match package
    .metadata
    .pointer("/console/portable")
    .and_then(serde_json::Value::as_bool)
  {
    Some(true) => Ok(Tier::Portable),
    Some(false) | None => application_tier(name),
  }
}

fn application_tier(name: &str) -> Result<Tier, Never> {
  Ok(
    match (
      name.starts_with("console-test-"),
      name.starts_with("console-application-"),
    ) {
      (true, _) => Tier::Tool,
      (false, true) => Tier::Application,
      (false, false) => Tier::Shared,
    },
  )
}

#[must_use]
fn grant(owner: &str, dependency: &Dependency) -> Result<Option<&'static [&'static str]>, Never> {
  match dependency.name.as_str() {
    "console-operating-system-limine-boot-entries" => Ok(Some(BOOT_SELECTION)),
    "console-device-external-programs" => external_grant(owner, dependency.kind),
    "console-operating-system-linux-input" => Ok(Some(&[
      "console-operating-system-linux",
      "console-operating-system-linux-display",
    ])),
    "console-operating-system-linux-vulkan" => {
      Ok(Some(&["console-operating-system-linux-display"]))
    }
    _ => rest_grant(dependency),
  }
}

fn external_grant(
  owner: &str,
  kind: DependencyKind,
) -> Result<Option<&'static [&'static str]>, Never> {
  const DEVELOPMENT: &[&str] = &[
    "console-device-error-upload-service",
    "console-input-keyboard-service",
    "console-operating-system-linux-process-supervision",
    "console-operating-system-configuration",
    // The connected session test launches the disposable guest on the build host.
    "console-operating-system-unified-extensible-firmware-interface",
    "console-core-video-decoding-aomedia-video-1",
    "console-kernel",
  ];

  Ok(match (owner, kind, DEVELOPMENT.contains(&owner)) {
    (_, DependencyKind::Development, true) => Some(DEVELOPMENT),
    (
      "console-operating-system-unified-extensible-firmware-interface",
      DependencyKind::Build,
      _,
    ) => Some(&["console-operating-system-unified-extensible-firmware-interface"]),
    ("console-media-sound-effects", DependencyKind::Build | DependencyKind::Development, _) => {
      Some(&["console-media-sound-effects"])
    }
    _ => Some(PROCESS_LAUNCH),
  })
}

fn rest_grant(dependency: &Dependency) -> Result<Option<&'static [&'static str]>, Never> {
  Ok(match dependency.name.as_str() {
    "console-operating-system" => dependency
      .features
      .iter()
      .any(|feature| matches!(feature.as_str(), "raw-input" | "kms"))
      .then_some(RAW_INPUT),
    "console-operating-system-limine-boot-entries"
    | "console-device-external-programs"
    | "console-operating-system-linux-input"
    | "console-operating-system-linux-vulkan" => None,
    _ => None,
  })
}

#[test]
fn workspace_dependencies_follow_tiers_and_privileged_grants() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let tiers: BTreeMap<_, _> = workspace
    .workspace_packages()
    .into_iter()
    .map(|package| {
      let Ok(classified) = tier(package);

      (package.name.as_str(), classified)
    })
    .collect();
  let mut violations = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let Ok(()) = note_package(package, &tiers, &mut violations);
  }

  let facade = workspace
    .workspace_packages()
    .into_iter()
    .find(|package| package.name.as_str() == "console-operating-system")
    .ok_or("the Linux facade is absent")?;
  assert!(
    !facade.features.contains_key("default"),
    "raw input grants must be opt-in"
  );
  assert!(violations.is_empty(), "{violations:#?}");

  Ok(())
}

fn note_package(
  package: &Package,
  tiers: &BTreeMap<&str, Tier>,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  let name = package.name.as_str();
  let Ok(from) = tier(package);

  for dependency in &package.dependencies {
    let Ok(()) = note_dependency(name, from, dependency, tiers, violations);
  }

  Ok(())
}

fn note_dependency(
  name: &str,
  from: Tier,
  dependency: &Dependency,
  tiers: &BTreeMap<&str, Tier>,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  let target = dependency.name.as_str();
  let Ok(granted) = grant(name, dependency);
  violations.extend(granted.and_then(|owners| {
    (!owners.contains(&name)).then(|| format!("{name} has no grant for {target}"))
  }));

  match (from, tiers.get(target), dependency.kind) {
    (
      Tier::Portable,
      Some(Tier::PrivilegedAdapter | Tier::Application | Tier::Tool),
      DependencyKind::Normal,
    )
    | (
      Tier::Shared | Tier::PrivilegedAdapter | Tier::Application,
      Some(Tier::Tool),
      DependencyKind::Normal,
    ) => {
      let _ = violations.insert(format!(
        "{name} violates its dependency tier by depending on {target}"
      ));
    }
    _ => {}
  }

  Ok(())
}
