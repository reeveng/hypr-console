//! A single Linux bundle includes all hardware integrations in the manifest.
use super::*;
use console_device_external_programs::command_for;
use console_core_iteration::Reject;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private_under};
use std::collections::BTreeMap;

fn programs(path: &Path, desired: impl Fn(&str) -> bool) -> Result<BTreeSet<String>> {
  let manifest = LocalFiles::run(filesystem::read_text(path))?;
  let mut names = BTreeSet::new();
  let mut section = None;

  for line in manifest.lines() {
    let entry = line
      .split_once('#')
      .map_or(line, |(before, _)| before)
      .trim();

    match (entry.as_bytes(), section) {
      ([b'[', ..], _) => section = desired(entry).then_some(()),
      ([], _) | (_, None) => {}
      ([_, ..], Some(())) => {
        validate_name(entry, path)?;
        let _ = names.insert(entry.to_owned());
      }
    }
  }

  Ok(names)
}

fn validate_name(entry: &str, path: &Path) -> Result<()> {
  let valid = match entry.as_bytes() {
    [b'a'..=b'z', rest @ ..] => rest
      .iter()
      .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-')),
    [] | [_, ..] => false,
  };
  valid.then_some(()).ok_or_else(|| {
    Failure::from(format!(
      "Invalid executable name {entry:?} in {}",
      path.display()
    ))
  })
}

pub(super) fn prerequisites(action: Action) -> Result<()> {
  let Ok(mut probe) = Program::PkgConfig.command();
  checked(probe.args([
    "--print-errors",
    "--exists",
    "libcrypt",
    "pam",
    "libseat",
    "wayland-client",
    "wayland-server",
    "vulkan",
  ]))?;

  match action {
    Action::Package | Action::Doctor => revision().map(|_| ()),
    Action::Build | Action::Verify => Ok(()),
  }
}

pub(super) struct Selection {
  programs: BTreeSet<String>,
  packages: BTreeSet<String>,
}

impl Selection {
  fn read() -> Result<Self> {
    let mut names = programs(Path::new("desktop.conf"), |section| section == "[build]")?;
    for required in ["console", "console-update", "session-start"] {
      let _program = names
        .get(required)
        .ok_or_else(|| format!("desktop.conf must build {required}"))?;
    }
    let machine_programs = programs(Path::new("machines.conf"), |section| {
      section.ends_with(".build]")
    })?;
    names.extend(machine_programs);
    Self::resolve(names)
  }

  fn resolve(names: BTreeSet<String>) -> Result<Self> {
    let Ok(mut cargo) = Program::Cargo.command();
    let bytes =
      capture(cargo.args(["metadata", "--locked", "--format-version", "1", "--no-deps"]))?;
    let metadata: cargo_metadata::Metadata = serde_json::from_slice(&bytes)?;
    let bins = metadata
      .workspace_packages()
      .into_iter()
      .flat_map(|package| {
        package
          .targets
          .iter()
          .reject(|target| !target.is_bin())
          .map(|target| (target.name.as_str(), package.name.as_str()))
      });
    let packages = owners(&names, bins)?;
    Ok(Self {
      programs: names,
      packages,
    })
  }

  fn command(&self) -> std::result::Result<Command, Never> {
    let Ok(mut build) = Program::Cargo.command();
    build
      .env_remove("CARGO_ENCODED_RUSTFLAGS")
      .env("RUSTFLAGS", "-C target-cpu=x86-64")
      .args([
        "build",
        "--release",
        "--locked",
        "-Ztrim-paths",
        "--config",
        "profile.release.trim-paths=\"all\"",
        "--target-dir",
        "target",
        "--target",
        LINUX.target,
      ]);

    for package in &self.packages {
      build.args(["-p", package]);
    }

    if self.packages.contains("console-compositor-wayland-service") {
      build.args(["--features", "console-compositor-wayland-service/vulkan"]);
    }

    for name in &self.programs {
      build.args(["--bin", name]);
    }

    Ok(build)
  }
}

fn owners<'a>(
  names: &BTreeSet<String>,
  bins: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<BTreeSet<String>> {
  let mut owners = BTreeMap::new();

  for (name, package) in bins.reject(|(name, _)| !names.contains(*name)) {
    match owners.entry(name) {
      std::collections::btree_map::Entry::Vacant(slot) => {
        let _ = slot.insert(package);
      }
      std::collections::btree_map::Entry::Occupied(_) => {
        return Err(format!("multiple workspace packages build {name}").into());
      }
    }
  }

  let mut selected = BTreeSet::new();

  for name in names {
    let package = owners
      .get(name.as_str())
      .ok_or_else(|| format!("no workspace binary {name}"))?;
    let _ = selected.insert(String::from(*package));
  }

  Ok(selected)
}

pub(super) fn revision() -> Result<Vec<u8>> {
  let Ok(mut git) = Program::Git.command();
  capture(git.args(["rev-parse", "--verify", "HEAD"]))
}

pub(super) fn prepare() -> Result<Selection> {
  let selection = Selection::read()?;
  println!(
    "Linux • {} binaries from {} packages",
    selection.programs.len(),
    selection.packages.len()
  );
  let Ok(mut command) = selection.command();
  inspect(OperatingSystem::Linux, &mut command)?;
  Ok(selection)
}

pub(super) fn run(action: Action, selection: Selection) -> Result<()> {
  let staging = Path::new(RELEASE_DIRECTORY);
  LocalFiles::run(filesystem::create_folders(staging))?;
  let lock = LocalFiles::run(filesystem::open_user_lock_file(&staging.join("linux.lock")))?;
  Effect::run(filesystem::try_lock(), &mut &lock)?;
  let Ok(mut build) = selection.command();
  checked(&mut build)?;

  match action {
    Action::Build => Ok(()),
    Action::Verify | Action::Package | Action::Doctor => verify(action, staging, &selection),
  }
}

fn verify(action: Action, staging: &Path, selection: &Selection) -> Result<()> {
  let binaries = Path::new("target").join(LINUX.target).join("release");
  let Ok(mut console) = command_for(binaries.join("console"));
  checked(console.arg("--help"))?;
  let home = LocalTemporaryDirectories::run(private_under(staging, "upgrade"))?;
  let result = verify_preferences(&binaries, &home);
  LocalFiles::run(filesystem::remove_folder_tree(home))?;
  result?;

  match action {
    Action::Package => package(staging, &binaries, &selection.programs),
    Action::Build | Action::Doctor | Action::Verify => Ok(()),
  }
}

#[doc = "Exercise the previous Linux settings layout without reading the build user's profile."]
fn verify_preferences(binaries: &Path, home: &Path) -> Result<()> {
  let home = LocalFiles::run(filesystem::canonicalize(home))?;
  let folder = console_device_locations::Base::Configuration.application_under(&home)?;
  LocalFiles::run(filesystem::create_folders(&folder))?;
  let defaults = folder.join("defaults");
  let speed = folder.join("pointer-speed");
  LocalFiles::run(whole(
    &defaults,
    b"# personal\nclock=12\ncaps-lock=default\n",
  ))?;
  LocalFiles::run(whole(&folder.join("caps-lock"), b"super\n"))?;
  LocalFiles::run(whole(&speed, b"-20\n"))?;

  let Ok(mut session) = command_for(binaries.join("session-start"));
  session.env_clear().arg("--migrate-defaults");
  let Ok(()) = console_device_locations::set_home(&mut session, &home);
  let expected = "# personal\nclock=12\ncaps-lock=default\npointer-speed=-20\n";
  for _ in 0..2 {
    checked(&mut session)?;
    let imported = LocalFiles::run(filesystem::read_text(&defaults))?;
    let legacy = LocalFiles::run(filesystem::read_text(&speed))?;
    match (imported.as_str(), legacy.as_str()) {
      (text, "-20\n") if text == expected => {}
      _ => return Err("Linux preference migration changed or lost settings".into()),
    }
  }
  Ok(())
}

fn package(staging: &Path, binaries: &Path, names: &BTreeSet<String>) -> Result<()> {
  let work = LocalTemporaryDirectories::run(private_under(staging, "linux"))?;
  let target = staging.join(LINUX.archive);
  let result = archive(&work, binaries, names, &target);
  LocalFiles::run(filesystem::remove_folder_tree(&work))?;
  result
}

fn archive(work: &Path, binaries: &Path, names: &BTreeSet<String>, target: &Path) -> Result<()> {
  let commit = revision()?;
  LocalFiles::run(whole(&work.join("revision"), &commit))?;
  let bundle = work.join("bundle.tar.gz");
  let canonical = LocalFiles::run(filesystem::canonicalize(binaries))?;
  let Ok(mut tar) = Program::Tar.command();
  checked(
    tar
      .args(["--owner=0", "--group=0", "--numeric-owner"])
      .arg("-czf")
      .arg(&bundle)
      .arg("--transform=s|^|bin/|;s|^bin/revision$|revision|")
      .arg("-C")
      .arg(work)
      .arg("revision")
      .arg("-C")
      .arg(canonical)
      .args(names),
  )?;
  check_members(&bundle, names)?;
  LocalFiles::run(filesystem::rename(bundle, target))?;
  println!("{}", target.display());
  Ok(())
}

fn check_members(bundle: &Path, names: &BTreeSet<String>) -> Result<()> {
  let Ok(mut list) = Program::Tar.command();
  let members = capture(list.arg("-tzf").arg(bundle))?;
  let expected = std::iter::once(String::from("revision"))
    .chain(names.iter().map(|name| format!("bin/{name}")));
  let listing = std::str::from_utf8(&members)?;

  match Equality::from(listing.lines().eq(expected)) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err("archive does not match the Linux manifest".into()),
  }
}

#[test]
fn packaging_includes_only_requested_binaries_and_the_revision() -> Result<()> {
  let work =
    LocalTemporaryDirectories::run(console_operating_system_temporary_directories::private("bundle"))?;
  let result = (|| -> Result<()> {
    let binaries = work.join("binaries");
    LocalFiles::run(filesystem::create_folders(&binaries))?;

    for name in ["console", "controller-game", "unselected"] {
      LocalFiles::run(whole(&binaries.join(name), name.as_bytes()))?;
    }

    let names = BTreeSet::from(["console".to_owned(), "controller-game".to_owned()]);
    let target = work.join(LINUX.archive);
    archive(&work, &binaries, &names, &target)?;
    let Ok(mut listing) = Program::Tar.command();
    let headers = capture(listing.arg("-tvzf").arg(&target))?;
    for header in std::str::from_utf8(&headers)?.lines() {
      assert_eq!(header.split_ascii_whitespace().nth(1), Some("0/0"));
    }
    let Ok(mut tar) = Program::Tar.command();
    let revision_record = capture(tar.arg("-xOzf").arg(&target).arg("revision"))?;
    let expected = revision()?;
    assert_eq!(revision_record, expected);
    Ok(())
  })();
  LocalFiles::run(filesystem::remove_folder_tree(work))?;
  result
}

#[test]
fn selects_each_owner_once_and_rejects_missing_or_ambiguous_bins() -> Result<()> {
  let names = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
  let bins = [("a", "shared"), ("b", "shared"), ("other", "unused")];
  assert_eq!(
    owners(&names, bins.into_iter())?,
    BTreeSet::from(["shared".to_owned()])
  );
  assert!(owners(&names, [("b", "shared")].into_iter()).is_err());
  assert!(owners(&names, bins.into_iter().chain([("a", "other")])).is_err());
  Ok(())
}
