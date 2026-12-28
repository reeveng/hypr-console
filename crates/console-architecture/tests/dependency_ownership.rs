//! Ownership of platform-specific Cargo dependencies.

use std::collections::BTreeSet;

use cargo_metadata::{Dependency, MetadataCommand, Package};
use console_core_never::Never;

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
