//! One release per operating system and architecture, independent of input devices.
use console_core_arguments::Presence;
use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};
use console_core_computer_concepts::{Equality, Membership};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Installed, LocalPrograms, Program, installed};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_operating_system_processes::Effect;
use console_operating_system_processes::commands::{COMMAND_BUDGET, capture_command, command_status};
use console_core_time::Duration;
use console_repository::distribution::{
  CONSOLE_OS, FIRMWARE, GENERATION, LINUX, OperatingSystem, RELEASE_DIRECTORY,
};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

#[path = "distribution/linux.rs"]
mod linux;

type Failure = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
  Doctor,
  Build,
  Verify,
  Package,
}

const USAGE: &str = "usage: cargo os <doctor|build|verify|package> SYSTEM... (linux, consoleos)";

fn request(args: &[String]) -> Result<(Action, Vec<OperatingSystem>)> {
  let (operation, systems) = args
    .split_first()
    .reject(|(_, systems)| systems.is_empty())
    .ok_or(USAGE)?;
  let action = parse_action(operation)?;
  let mut selected = Vec::new();

  for system in systems {
    let os = select_system(system, &selected)?;
    selected.push(os);
  }

  Ok((action, selected))
}

fn parse_action(operation: &str) -> Result<Action> {
  match operation {
    "doctor" => Ok(Action::Doctor),
    "build" => Ok(Action::Build),
    "verify" => Ok(Action::Verify),
    "package" => Ok(Action::Package),
    _ => Err(USAGE.into()),
  }
}

fn select_system(system: &str, selected: &[OperatingSystem]) -> Result<OperatingSystem> {
  let os = match system {
    "linux" => OperatingSystem::Linux,
    "consoleos" => OperatingSystem::ConsoleOs,
    _ => return Err(format!("unknown operating system {system:?}. {USAGE}").into()),
  };

  match Membership::from(selected.contains(&os)) {
    Membership::Included => Err(format!("duplicate operating system {system}").into()),
    Membership::Excluded => Ok(os),
  }
}

#[doc = "Packaging holds the selection lock until the matching inventory is durable."]
fn main() -> Result<()> {
  let args: Vec<_> = std::env::args().skip(1).collect();
  let (action, systems) = request(&args)?;
  let plans = systems
    .iter()
    .map(|&os| prepare(os, action))
    .collect::<Result<Vec<_>>>()?;

  match action {
    Action::Doctor => Ok(()),
    Action::Build | Action::Verify => execute(action, plans),
    Action::Package => {
      let directory = Path::new(RELEASE_DIRECTORY);
      LocalFiles::run(filesystem::create_folders(directory))?;
      let path = directory.join("package.lock");
      let guard = LocalFiles::run(filesystem::open_user_lock_file(&path))?;
      Effect::run(filesystem::try_lock(), &mut &guard)?;
      execute(action, plans)?;
      manifest(directory, &systems)
    }
  }
}

fn execute(action: Action, plans: Vec<Plan>) -> Result<()> {
  for plan in plans {
    match plan {
      Plan::Linux(selection) => linux::run(action, selection)?,
      Plan::ConsoleOs => native(action)?,
    }
  }

  Ok(())
}

enum Plan {
  Linux(linux::Selection),
  ConsoleOs,
}

fn prepare(os: OperatingSystem, action: Action) -> Result<Plan> {
  prerequisites(os, action)?;

  match os {
    OperatingSystem::Linux => {
      let selection = linux::prepare()?;
      Ok(Plan::Linux(selection))
    }
    OperatingSystem::ConsoleOs => {
      let Ok(mut cargo) = Program::Cargo.command();
      cargo.args([
        "build",
        "--locked",
        "--release",
        "--target",
        CONSOLE_OS.target,
        "-p",
        FIRMWARE,
        "--features",
        GENERATION,
      ]);
      inspect(os, &mut cargo)?;
      Ok(Plan::ConsoleOs)
    }
  }
}

fn manifest(directory: &Path, systems: &[OperatingSystem]) -> Result<()> {
  let mut checksums = String::new();
  let mut builds = Vec::new();

  for &os in systems {
    let Ok(release) = os.release();
    let name = release.archive;
    let Ok(mut hash) = Program::Sha256sum.command();
    let bytes = capture(hash.current_dir(directory).arg(name))?;
    let line = std::str::from_utf8(&bytes)?;
    let digest = checksum_record(os, line)?;
    checksums.push_str(line);
    builds.push(serde_json::json!({
      "os": release.name, "target": release.target, "asset": name, "sha256": digest,
    }));
  }

  let release = serde_json::to_vec_pretty(&serde_json::json!({"builds": builds}))?;
  LocalFiles::run(whole(&directory.join("release.json"), &release))?;
  LocalFiles::run(whole(
    &directory.join("checksums.sha256"),
    checksums.as_bytes(),
  ))?;
  Ok(())
}

fn checksum_record(os: OperatingSystem, line: &str) -> Result<&str> {
  let Ok(release) = os.release();
  let archive = release.archive;
  let digest = line
    .strip_suffix(&format!("  {archive}\n"))
    .ok_or("invalid checksum record")?;
  Some(digest)
    .reject(|value| value.len() != 64)
    .reject(|value| !value.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .ok_or_else(|| Failure::from("invalid SHA-256"))
}

#[doc = "Ask Cargo for the release units without executing build scripts."]
fn inspect(os: OperatingSystem, build: &mut Command) -> Result<()> {
  let graph = capture(build.args(["-Z", "unstable-options", "--unit-graph"]))?;
  let count = validate(os, &graph)?;
  let Ok(release) = os.release();
  println!(
    "{} {} • {count} target packages",
    release.name, release.target
  );
  Ok(())
}

fn capture(command: &mut Command) -> Result<Vec<u8>> {
  let output = Effect::run(capture_command(COMMAND_BUDGET), command)?;

  match output.status.code() {
    Some(0) => Ok(output.stdout),
    Some(_) | None => {
      let diagnostic = String::from_utf8(output.stderr)
        .map_err(|error| format!("{command:?} failed with {}: {error}", output.status))?;
      Err(format!("{command:?} failed: {diagnostic}").into())
    }
  }
}

fn checked(command: &mut Command) -> Result<()> {
  let status = Effect::run(command_status(Duration::from_secs(7200)), command)?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(format!("{command:?} exited with {status}").into()),
  }
}

fn prerequisites(os: OperatingSystem, action: Action) -> Result<()> {
  let Ok(tools) = required_tools(os, action);
  let mut missing = Vec::new();

  for tool in tools {
    let Ok(found) = LocalPrograms::run(installed(tool));

    match found {
      Installed::Yes => {}
      Installed::No => missing.push(tool),
    }
  }

  match missing.as_slice() {
    [] => check_targets(os, action),
    [_, ..] => Err(format!("{os:?} requires {}", missing.join(", ")).into()),
  }
}

fn required_tools(
  os: OperatingSystem,
  action: Action,
) -> std::result::Result<Vec<&'static str>, Never> {
  let mut tools = vec!["cargo", "rustc", "cc"];
  let extra: &[&str] = match (os, action) {
    (OperatingSystem::Linux, Action::Verify | Action::Build) => &["pkg-config"],
    (OperatingSystem::Linux, Action::Doctor | Action::Package) => {
      &["pkg-config", "gzip", "sha256sum", "git", "tar"]
    }
    (OperatingSystem::ConsoleOs, Action::Build) => &["ld"],
    (OperatingSystem::ConsoleOs, Action::Verify) => &["ld", "timeout", "llvm-objdump"],
    (OperatingSystem::ConsoleOs, Action::Doctor | Action::Package) => {
      &["ld", "timeout", "llvm-objdump", "gzip", "sha256sum"]
    }
  };
  tools.extend_from_slice(extra);
  Ok(tools)
}

#[doc = "The freestanding Calculator payload also uses the Linux target's object format."]
fn check_targets(os: OperatingSystem, action: Action) -> Result<()> {
  target_installed(LINUX.target)?;

  match os {
    OperatingSystem::Linux => linux::prerequisites(action),
    OperatingSystem::ConsoleOs => target_installed(CONSOLE_OS.target),
  }
}

fn target_installed(target: &str) -> Result<()> {
  let Ok(mut rustc) = Program::Rustc.command();
  let path = capture(rustc.args(["--print", "target-libdir", "--target", target]))?;
  let text = std::str::from_utf8(&path)?;
  let directory = text.trim();
  let diagnostic = format!("missing Rust target, run rustup target add {target}");
  let entries = LocalFiles::run(filesystem::read_directory(directory))
    .map_err(|error| format!("{diagnostic} ({error})"))?;

  for entry in entries {
    let file = entry?;
    let name = file.file_name();
    let core = name
      .to_str()
      .and_then(|name| name.strip_prefix("libcore-"))
      .and_then(|stem| stem.strip_suffix(".rlib"));

    match Presence::from(core.is_some()) {
      Presence::Present => return Ok(()),
      Presence::Absent => {}
    }
  }

  Err(diagnostic.into())
}

type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn validate(os: OperatingSystem, graph: &[u8]) -> Result<u64> {
  let plan: Fields<'_> = serde_json::from_slice(graph)?;
  let raw = plan.get("units").ok_or("missing Cargo units")?;
  let units: Vec<Fields<'_>> = serde_json::from_str(raw.get())?;
  let packages = target_packages(os, &units)?;
  check_providers(os, &packages)?;
  let Ok(count) = fixed_index(packages.len());
  Ok(count)
}

#[doc = "Build scripts and procedural macros execute on the host. Their platform is null."]
fn target_packages(os: OperatingSystem, units: &[Fields<'_>]) -> Result<BTreeSet<String>> {
  let mut packages = BTreeSet::new();

  for unit in units {
    let platform = unit.get("platform").ok_or("missing unit platform")?;
    let target: Option<String> = serde_json::from_str(platform.get())?;

    match target {
      None => {}
      Some(triple) => {
        let name = target_package(os, &triple, unit)?;
        let _ = packages.insert(name);
      }
    }
  }

  Ok(packages)
}

fn target_package(os: OperatingSystem, triple: &str, unit: &Fields<'_>) -> Result<String> {
  let Ok(release) = os.release();

  match Equality::from(triple == release.target) {
    Equality::Equal => {}
    Equality::Unequal => return Err(format!("unexpected target {triple:?}").into()),
  }

  let raw = unit.get("pkg_id").ok_or("missing package ID")?;
  let id: String = serde_json::from_str(raw.get())?;
  package_name(&id)
}

fn package_name(id: &str) -> Result<String> {
  let (source, version) = id.rsplit_once('#').ok_or("invalid Cargo package ID")?;

  match version.split_once('@') {
    Some((name, _)) => Ok(name.to_owned()),
    None => {
      let name = source.rsplit('/').next().ok_or("missing package name")?;
      Ok(name.to_owned())
    }
  }
}

fn check_providers(os: OperatingSystem, packages: &BTreeSet<String>) -> Result<()> {
  let (required, forbidden): (&str, &[&str]) = match os {
    OperatingSystem::Linux => (
      "console-operating-system-linux",
      &[
        "console-operating-system-consoleos",
        FIRMWARE,
        "console-kernel",
      ],
    ),
    OperatingSystem::ConsoleOs => (
      "console-operating-system-consoleos",
      &[
        "console-operating-system-linux",
        "console-operating-system-hosted",
        "rustix",
        "libc",
      ],
    ),
  };

  for name in packages {
    check_package(os, name, forbidden)?;
  }

  match Membership::from(packages.contains(required)) {
    Membership::Included => Ok(()),
    Membership::Excluded => Err(format!("missing {required} in target graph").into()),
  }
}

fn check_package(os: OperatingSystem, name: &str, forbidden: &[&str]) -> Result<()> {
  let blocked = forbidden
    .iter()
    .flat_map(|family| name.strip_prefix(family))
    .any(|tail| matches!(tail.as_bytes(), [] | [b'-', ..]));

  match Membership::from(blocked) {
    Membership::Excluded => Ok(()),
    Membership::Included => Err(format!("{name} cannot ship on {os:?}").into()),
  }
}

fn native(action: Action) -> Result<()> {
  let Ok(mut cargo) = Program::Cargo.command();
  let arguments = [
    "--locked",
    "--quiet",
    "-p",
    "console-development-tasks",
    "--example",
    "kernel-usb",
    "--target-dir",
    "target/consoleos/host",
  ];

  let operation = match action {
    Action::Build => "image",
    Action::Verify => "verify-build",
    Action::Package => "package",
    Action::Doctor => return Ok(()),
  };

  match action {
    Action::Verify | Action::Package => {
      let Ok(mut tests) = Program::Cargo.command();
      checked(tests.arg("test").args(arguments))?;
    }
    Action::Build | Action::Doctor => {}
  }

  checked(
    cargo
      .arg("run")
      .args(arguments)
      .args(["--", "--distribution", operation]),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn a_smaller_selection_excludes_previous_archives() -> Result<()> {
    use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
    let directory = LocalTemporaryDirectories::run(private("os-manifest"))?;
    let result = check_inventory(&directory);
    LocalFiles::run(filesystem::remove_folder_tree(directory))?;
    result
  }

  fn check_inventory(directory: &Path) -> Result<()> {
    let systems = [OperatingSystem::Linux, OperatingSystem::ConsoleOs];
    for os in systems {
      let Ok(release) = os.release();
      LocalFiles::run(whole(
        &directory.join(release.archive),
        release.name.as_bytes(),
      ))?;
    }
    manifest(directory, &systems)?;
    let Ok(mut verify) = Program::Sha256sum.command();
    checked(
      verify
        .current_dir(directory)
        .args(["--check", "checksums.sha256"]),
    )?;
    manifest(directory, &[OperatingSystem::ConsoleOs])?;
    for name in ["checksums.sha256", "release.json"] {
      let records = LocalFiles::run(filesystem::read_text(directory.join(name)))?;
      assert!(!records.contains(LINUX.archive));
      assert!(records.contains(CONSOLE_OS.archive));
    }
    Ok(())
  }

  #[test]
  fn checksum_requires_the_exact_archive_and_a_full_digest() -> Result<()> {
    let digest = "f".repeat(64);
    let os = OperatingSystem::Linux;
    let line = format!("{digest}  {}\n", LINUX.archive);
    let parsed = checksum_record(os, &line)?;
    assert_eq!(parsed, digest);
    let invalid = format!("bad  {}\n", LINUX.archive);
    assert!(matches!(
      checksum_record(OperatingSystem::ConsoleOs, &line),
      Err(_)
    ));
    assert!(matches!(checksum_record(os, &invalid), Err(_)));
    Ok(())
  }

  #[test]
  fn an_explicit_list_preserves_order_and_rejects_duplicates() -> Result<()> {
    let args = ["build", "consoleos", "linux"].map(String::from);
    let parsed = request(&args)?;
    assert_eq!(
      parsed,
      (
        Action::Build,
        vec![OperatingSystem::ConsoleOs, OperatingSystem::Linux]
      )
    );
    assert!(matches!(request(&["build".to_owned()]), Err(_)));
    assert!(matches!(
      request(&["build", "linux", "linux"].map(String::from)),
      Err(_)
    ));
    Ok(())
  }

  #[test]
  fn inputs_and_session_names_do_not_select_releases() {
    for name in [
      "desktop",
      "handheld",
      "mobile",
      "controller",
      "game",
      "cachyos",
    ] {
      assert!(matches!(
        request(&["package".to_owned(), name.to_owned()]),
        Err(_)
      ));
    }

    assert!(matches!(
      request(&["package".to_owned(), "linux".to_owned(), "game".to_owned()]),
      Err(_)
    ));
  }

  #[test]
  fn checks_only_target_providers_in_the_resolved_release() -> Result<()> {
    for (os, expected, other) in [
      (
        OperatingSystem::Linux,
        "console-operating-system-linux",
        "console-operating-system-consoleos-files",
      ),
      (
        OperatingSystem::ConsoleOs,
        "console-operating-system-consoleos",
        "console-operating-system-linux-files",
      ),
    ] {
      let Ok(release) = os.release();
      let target = release.target;
      let provider =
        json!({"platform":target,"pkg_id":format!("path+file:///crates/{expected}#0.1.0")});
      let host = json!({"platform":null,"pkg_id":format!("path+file:///crates/{other}#0.1.0")});
      let leak =
        json!({"platform":target,"pkg_id":format!("path+file:///crates/renamed#{other}@0.1.0")});
      let valid = json!({"units":[host, provider]}).to_string();
      let missing = json!({"units":[host]}).to_string();
      let invalid = json!({"units":[provider, leak]}).to_string();
      let count = validate(os, valid.as_bytes())?;
      assert_eq!(count, 1);
      assert!(matches!(validate(os, missing.as_bytes()), Err(_)));
      assert!(matches!(validate(os, invalid.as_bytes()), Err(_)));
    }

    Ok(())
  }
}
