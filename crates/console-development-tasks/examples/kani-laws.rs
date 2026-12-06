//! Run Kani library harnesses in the workspace packages that own them.

use cargo_metadata::{Metadata, MetadataCommand, Package, TargetKind};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_directory_listing::{Descend, LocalDirectories, recursive};
use console_core_external_programs::Program;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::ExitCode;

type Failure = Box<dyn std::error::Error>;

fn find_proof(directory: &Path) -> io::Result<Option<()>> {
  let Ok(entries) = LocalDirectories::run(recursive(directory, |_| Descend::Into));

  for entry in entries {
    let path = match entry {
      Ok(path) => path,
      Err(unlisted) => match (unlisted.fault.kind() == io::ErrorKind::NotFound).then_some(()) {
        Some(()) => continue,
        None => return Err(unlisted.fault),
      },
    };

    match (path.extension() == Some(OsStr::new("rs"))).then_some(()) {
      Some(()) => {}
      None => continue,
    }

    let metadata = LocalFiles::run(filesystem::link_metadata(&path))?;

    match metadata.file_type().is_file().then_some(()) {
      Some(()) => {}
      None => continue,
    }

    let source = LocalFiles::run(console_core_atomic_writes::read_text(&path))?;

    let found = source
      .lines()
      .map(str::trim)
      .any(|line| line == "#[kani::proof]" || line.starts_with("#[kani::proof_for_contract("));

    match found.then_some(()) {
      Some(()) => return Ok(Some(())),
      None => {}
    }
  }

  Ok(None)
}

fn proof_libraries(metadata: &Metadata) -> Result<Vec<&Package>, Failure> {
  let libraries = metadata.workspace_packages().into_iter().filter(|package| {
    package
      .targets
      .iter()
      .flat_map(|target| &target.kind)
      .any(|kind| *kind == TargetKind::Lib)
  });
  let mut packages = Vec::new();

  for package in libraries {
    let directory = package.manifest_path.parent().ok_or_else(|| {
      io::Error::other(format!("package has no source directory: {}", package.name))
    })?;
    let in_source = find_proof(directory.join("src").as_std_path())?;
    let found = match in_source {
      Some(()) => Some(()),
      None => find_proof(directory.join("proofs").as_std_path())?,
    };

    match found {
      Some(()) => packages.push(package),
      None => {}
    }
  }

  packages.sort_unstable_by(|left, right| left.name.cmp(&right.name));

  Ok(packages)
}

fn run() -> Result<ExitCode, Failure> {
  let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
    .parent()
    .and_then(Path::parent)
    .ok_or_else(|| io::Error::other("could not find the workspace"))?;
  let metadata = MetadataCommand::new()
    .current_dir(workspace)
    .no_deps()
    .other_options(vec![String::from("--locked")])
    .exec()?;
  let mut packages = proof_libraries(&metadata)?;
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let (selected, flags): (_, &[_]) = match arguments.split_first() {
    Some((selector, remaining)) => match (selector.to_str(), remaining) {
      (Some("--list"), []) => {
        for package in packages {
          println!("{}", package.name);
        }

        return Ok(ExitCode::SUCCESS);
      }
      (Some("--all"), forwarded) => (packages, forwarded),
      (Some(_) | None, forwarded) => {
        packages.retain(|candidate| OsStr::new(candidate.name.as_str()) == selector);
        (packages, forwarded)
      }
    },
    None => (packages, &[]),
  };

  match selected.as_slice() {
    [] => {
      return Err(Box::new(io::Error::other(
        "no matching workspace library with Kani proofs",
      )));
    }
    [_, ..] => {}
  }

  let Ok(mut version) = Program::Cargo.command();
  version.current_dir(workspace).args(["kani", "--version"]);
  let version_status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    &mut version,
  )?;

  match version_status.success().then_some(()) {
    Some(()) => {}
    None => return Err(Box::new(io::Error::other("cargo kani is unavailable"))),
  }

  let artifacts = metadata.target_directory.join("kani-laws");
  let mut failed = Vec::new();

  for package in selected {
    let name = package.name.as_str();
    let directory = package
      .manifest_path
      .parent()
      .ok_or_else(|| io::Error::other(format!("package has no source directory: {name}")))?;
    println!("Kani {name}");
    let Ok(mut cargo) = Program::Cargo.command();
    cargo
      .current_dir(directory.as_std_path())
      .args(["kani", "--lib", "--target-dir"])
      .arg(artifacts.as_std_path())
      .args(flags);
    let status = console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      &mut cargo,
    )?;

    match status.success().then_some(()) {
      Some(()) => {}
      None => failed.push(name),
    }
  }

  match failed.as_slice() {
    [] => Ok(ExitCode::SUCCESS),
    [_, ..] => {
      eprintln!("Kani failed for {}", failed.join(", "));
      Ok(ExitCode::FAILURE)
    }
  }
}

fn main() -> ExitCode {
  match run() {
    Ok(status) => status,
    Err(fault) => {
      eprintln!("{fault}");
      ExitCode::FAILURE
    }
  }
}
