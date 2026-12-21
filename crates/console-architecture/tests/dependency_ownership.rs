//! Ownership of platform-specific Cargo dependencies.

use std::collections::BTreeSet;

use cargo_metadata::MetadataCommand;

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
    let name = package.name.as_str();

    for dependency in &package.dependencies {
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
    }
  }

  assert!(violations.is_empty(), "{violations:#?}");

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
        .filter_map(|dependency| match dependency.name.as_str() {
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
