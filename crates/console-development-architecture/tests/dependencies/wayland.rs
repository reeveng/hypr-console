//! Library callers can use typed surfaces and observations.
//! Protocol bindings and dispatch belong in platform adapters or the compositor host.

use std::collections::BTreeSet;

use cargo_metadata::MetadataCommand;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_repository::sources::{self, LocalSources, Spelled};

use super::Failure;

fn native_import(text: &str) -> Result<Spelled, Never> {
  match (text.find("wayland"), text.find("console_operating_system")) {
    (None, None) => return Ok(Spelled::No),
    _ => {}
  }

  let code: String = text
    .lines()
    .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
    .flat_map(str::split_whitespace)
    .collect();
  let Ok(untyped) = untyped_import(&code);
  let native = code.split("::wayland::").skip(1).any(|path| {
    ![
      "surface::",
      "memory;",
      "memory::",
      "idle::",
      "key_repeat::",
      "waiting::Activity",
      "thumbnails::",
    ]
    .iter()
    .any(|module| path.starts_with(module))
  });

  Ok(match Spelled::from(untyped == Spelled::Yes) {
    Spelled::Yes => Spelled::Yes,
    Spelled::No => Spelled::from(native),
  })
}

fn untyped_import(code: &str) -> Result<Spelled, Never> {
  let untyped = match Spelled::from(
    [
      "pubuseconsole_operating_system::*",
      "::wayland;",
      "::waylandas",
    ]
    .into_iter()
    .any(|pattern| code.contains(pattern)),
  ) {
    Spelled::Yes => true,
    Spelled::No => code
      .split("console_operating_system::{")
      .skip(1)
      .any(|group| {
        group.split(';').next().is_some_and(|imports| {
          imports.split(',').any(|item| match item {
            "wayland" | "wayland}" => true,
            _ => ["waylandas", "wayland::"]
              .into_iter()
              .any(|prefix| item.starts_with(prefix)),
          })
        })
      }),
  };
  Ok(Spelled::from(untyped))
}

// These libraries form one resident server. Only its executable is installed.
// Keep protocol objects inside that server, including across Cargo boundaries.
const COMPOSITOR_HOST: &[&str] = &[
  "console-compositor-wayland-service",
  "console-compositor-wayland-buffers",
  "console-compositor-wayland-desktop",
  "console-compositor-wayland-native",
  "console-compositor-wayland-seat",
  "console-compositor-xwayland",
];

#[test]
fn the_wayland_server_is_private_to_the_compositor() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let mut violations = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let owner = package.name.as_str();
    if COMPOSITOR_HOST.contains(&owner) {
      assert_eq!(package.publish.as_deref(), Some([].as_slice()), "{owner}");
      continue;
    }

    for dependency in &package.dependencies {
      let name = dependency.name.as_str();
      if COMPOSITOR_HOST.contains(&name)
        || (name == "console-operating-system"
          && dependency.features.iter().any(|feature| feature == "wayland-server"))
      {
        let _added = violations.insert(format!("{owner} imports {name}"));
      }
    }
  }

  assert!(violations.is_empty(), "{violations:#?}");
  Ok(())
}

#[test]
fn libraries_keep_wayland_protocols_out_of_their_interfaces() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(&root).no_deps().exec()?;
  let mut violations = BTreeSet::new();

  for package in workspace
    .workspace_packages()
    .into_iter()
    .reject(|package| {
      let name = package.name.as_str();
      name.starts_with("console-operating-system") || COMPOSITOR_HOST.contains(&name)
    })
    .flat_map(|package| {
      package
        .targets
        .iter()
        .flat_map(move |target| target.is_lib().then_some(package))
    })
  {
    check_library(package, &root, &mut violations)?;
  }

  assert!(
    violations.is_empty(),
    "native Wayland in library sources {violations:#?}"
  );
  Ok(())
}

fn check_library(
  package: &cargo_metadata::Package,
  root: &std::path::Path,
  violations: &mut BTreeSet<std::path::PathBuf>,
) -> Result<(), Failure> {
  let directory = package
    .manifest_path
    .parent()
    .ok_or("missing crate directory")?;
  let under = directory.as_std_path().join("src");
  let binaries = under.join("bin");
  let Ok(files) = LocalSources::run(sources::under(&under));

  for path in files.iter().reject(|path| path.starts_with(&binaries)) {
    let text = LocalFiles::run(filesystem::read_text(path))?;
    let Ok(import) = native_import(&text);

    let relative = path.strip_prefix(root)?;
    violations.extend((import == Spelled::Yes).then(|| relative.to_owned()));
  }

  Ok(())
}

#[test]
fn arguments_and_match_arms_are_not_wayland_imports() {
  for code in [
    "crate::Effect::run(crate::connect(), wayland).map_err(Error::Connect)?;",
    "match state { Pressed => context.push(at),\n wayland_client::WEnum::Unknown(_) => {} }",
  ] {
    assert!(matches!(native_import(code), Ok(Spelled::No)), "{code}");
  }
}

#[test]
fn native_reexports_include_multiline_and_aliased_imports() {
  for code in [
    "pub use console_operating_system::wayland::{\n Connections, LocalWayland,\n};",
    "pub use console_operating_system::wayland::color_transform::*;",
    "use console_operating_system::wayland::client as native;",
    "pub use console_operating_system::wayland;",
    "pub use console_operating_system::{self, wayland as native};",
    "pub use console_operating_system::*;",
  ] {
    assert!(matches!(native_import(code), Ok(Spelled::Yes)));
  }

  assert!(matches!(
    native_import(
      "pub use console_operating_system::wayland::surface::{Surface, SurfaceProvider};"
    ),
    Ok(Spelled::No)
  ));
}
