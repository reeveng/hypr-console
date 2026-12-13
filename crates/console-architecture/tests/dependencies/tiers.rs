//! First-party dependency tiers and the grants for privileged adapters.

use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::{Dependency, DependencyKind, MetadataCommand, Package};
use console_core_never::Never;

use super::{Failure, Membership};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tier {
  Portable,
  Shared,
  PrivilegedAdapter,
  Application,
  Tool,
}

const RAW_INPUT: &[&str] = &[
  "console-compositor-service-wayland",
  "console-input-controller",
  "console-input-focus",
  "console-input-gamepad",
  "console-input-touchscreen",
  "console-login-greeter",
  "console-recovery",
];

const BOOT_SELECTION: &[&str] = &["console-manifest-engine", "console-recovery"];

const PROCESS_LAUNCH: &[&str] = &[
  "console-application-books",
  "console-application-browser",
  "console-application-calendar",
  "console-application-camera",
  "console-application-downloads",
  "console-application-files",
  "console-application-habits",
  "console-application-music",
  "console-application-settings",
  "console-application-settings-battery",
  "console-application-settings-general",
  "console-application-settings-language",
  "console-application-settings-network",
  "console-application-settings-security",
  "console-application-settings-sound",
  "console-application-settings-theme",
  "console-application-settings-wallpaper",
  "console-application-software-store",
  "console-applications",
  "console-architecture",
  "console-awake",
  "console-boot-entries",
  "console-browser-renderer-chromium",
  "console-bus",
  "console-button-guide",
  "console-compositor",
  "console-compositor-service-wayland",
  "console-control-center",
  "console-default-applications",
  "console-development-tasks",
  "console-device",
  "console-device-name",
  "console-events",
  "console-input-controller",
  "console-input-dictation",
  "console-input-gamepad",
  "console-input-keyboard",
  "console-input-mapping",
  "console-lock-screen",
  "console-login-window",
  "console-manifest-engine",
  "console-manifest-migrations",
  "console-manifest-publish",
  "console-music-service",
  "console-night-light",
  "console-notifications",
  "console-operating-system-audio",
  "console-operating-system-dependency-check",
  "console-operating-system-error-upload",
  "console-operating-system-linux",
  "console-operating-system-calendar-linux",
  "console-operating-system-linux-resource-usage",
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
  "console-pictures",
  "console-program-contract",
  "console-program-runtime",
  "console-recovery",
  "console-rename",
  "console-repository",
  "console-response-times",
  "console-resume",
  "console-session",
  "console-session-cachyos",
  "console-status-bar",
  "console-stream-privacy",
  "console-syncthing",
  "console-test-checks",
  "console-test-desktop",
  "console-test-stages",
  "console-vocabulary",
  "console-wallpaper",
  "console-weather-client",
];

#[must_use]
fn tier(package: &Package) -> Result<Tier, Never> {
  let name = package.name.as_str();

  Ok(
    match (
      name,
      Membership::from(name.starts_with("console-compositor-service-")),
    ) {
      (
        "console-operating-system-linux"
        | "console-operating-system-calendar-linux"
        | "console-operating-system-battery-linux"
        | "console-operating-system-file-watching-linux"
        | "console-operating-system-process-supervision-linux"
        | "console-operating-system-processor-budget-linux"
        | "console-operating-system-processor-budget-standard-library"
        | "console-operating-system-wall-clock-linux"
        | "console-operating-system-wall-clock-standard-library"
        | "console-operating-system-linux-descriptor-polling"
        | "console-operating-system-linux-display"
        | "console-operating-system-linux-vulkan"
        | "console-operating-system-linux-input"
        | "console-operating-system-linux-interprocess-communication"
        | "console-operating-system-unix"
        | "console-wayland"
        | "console-core-external-programs"
        | "console-boot-entries",
        _,
      )
      | (_, Membership::Included) => Tier::PrivilegedAdapter,
      ("console-architecture" | "console-development-tasks" | "console-vocabulary", _) => {
        Tier::Tool
      }
      (_, Membership::Excluded) => match package
        .metadata
        .pointer("/console/portable")
        .and_then(serde_json::Value::as_bool)
      {
        Some(true) => Tier::Portable,
        Some(false) | None => match (
          name.starts_with("console-test-"),
          name.starts_with("console-application-"),
        ) {
          (true, _) => Tier::Tool,
          (false, true) => Tier::Application,
          (false, false) => Tier::Shared,
        },
      },
    },
  )
}

#[must_use]
fn grant(owner: &str, dependency: &Dependency) -> Result<Option<&'static [&'static str]>, Never> {
  Ok(match dependency.name.as_str() {
    "console-boot-entries" => Some(BOOT_SELECTION),
    "console-core-external-programs" => match (owner, dependency.kind) {
      ("console-operating-system-process-supervision-linux", DependencyKind::Development) => {
        Some(&["console-operating-system-process-supervision-linux"])
      }
      (
        "console-core-atomic-writes"
        | "console-core-video-decoding-aomedia-video-1"
        | "console-kernel",
        DependencyKind::Development,
      ) => Some(&[
        "console-core-atomic-writes",
        "console-core-video-decoding-aomedia-video-1",
        "console-kernel",
      ]),
      (
        "console-operating-system-unified-extensible-firmware-interface",
        DependencyKind::Build,
      ) => Some(&["console-operating-system-unified-extensible-firmware-interface"]),
      ("console-sound-effects", DependencyKind::Build | DependencyKind::Development) => {
        Some(&["console-sound-effects"])
      }
      _ => Some(PROCESS_LAUNCH),
    },
    "console-operating-system-linux-input" => Some(&[
      "console-operating-system-linux",
      "console-operating-system-linux-display",
    ]),
    "console-operating-system-linux-vulkan" => Some(&["console-operating-system-linux-display"]),
    "console-operating-system-linux" => dependency
      .features
      .iter()
      .any(|feature| feature == "raw-input")
      .then_some(RAW_INPUT),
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
    let name = package.name.as_str();
    let Ok(from) = tier(package);

    for dependency in &package.dependencies {
      let target = dependency.name.as_str();
      let Ok(granted) = grant(name, dependency);
      let disallowed = granted.is_some_and(|owners| !owners.contains(&name));

      match Membership::from(disallowed) {
        Membership::Included => {
          let _ = violations.insert(format!("{name} has no grant for {target}"));
        }
        Membership::Excluded => {}
      }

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
    }
  }

  let facade = workspace
    .workspace_packages()
    .into_iter()
    .find(|package| package.name.as_str() == "console-operating-system-linux")
    .ok_or("the Linux facade is absent")?;
  assert!(
    !facade.features.contains_key("default"),
    "raw input grants must be opt-in"
  );
  assert!(violations.is_empty(), "{violations:#?}");

  Ok(())
}
