//! Run Kani harnesses in the workspace packages that own them.

use cargo_metadata::{Metadata, MetadataCommand, Package, Target};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_operating_system_directory_listing::{Descend, LocalDirectories, recursive};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_iteration::reject::*;
use console_core_never::Never;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::ExitCode;

type Failure = Box<dyn std::error::Error>;

enum Proof {
  Found,
  NotFound,
}

impl From<bool> for Proof {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Found,
      false => Self::NotFound,
    }
  }
}

fn find_proof(directory: &Path) -> io::Result<Proof> {
  let Ok(entries) = LocalDirectories::run(recursive(directory, |_| Descend::Into));

  for entry in entries {
    let path = match entry {
      Ok(path) => path,
      Err(unlisted) => match unlisted.fault.kind().cmp(&io::ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => continue,
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          return Err(unlisted.fault);
        }
      },
    };

    match Equality::from(path.extension() == Some(OsStr::new("rs"))) {
      Equality::Equal => {}
      Equality::Unequal => continue,
    }

    let metadata = LocalFiles::run(filesystem::link_metadata(&path))?;

    match RegularFile::from(metadata.file_type().is_file()) {
      RegularFile::Regular => {}
      RegularFile::Other => continue,
    }

    let source = LocalFiles::run(console_operating_system_atomic_writes::read_text(&path))?;

    let found = source.lines().map(str::trim).any(|line| match line {
      "#[kani::proof]" => true,
      _ => line.starts_with("#[kani::proof_for_contract("),
    });

    match Proof::from(found) {
      Proof::Found => return Ok(Proof::Found),
      Proof::NotFound => {}
    }
  }

  Ok(Proof::NotFound)
}

enum ProofTarget<'a> {
  Library,
  Binary(&'a Target),
}

fn proof_target(package: &Package) -> Result<Option<ProofTarget<'_>>, Never> {
  let library = package.targets.iter().find(|target| target.is_lib());

  Ok(library.map(|_| ProofTarget::Library).or_else(|| {
    let mut bins = package.targets.iter().reject(|target| !target.is_bin());

    match (bins.next(), bins.next()) {
      (Some(target), None) => Some(ProofTarget::Binary(target)),
      (None, _) | (Some(_), Some(_)) => None,
    }
  }))
}

fn proof_packages(metadata: &Metadata) -> Result<Vec<(&Package, ProofTarget<'_>)>, Failure> {
  let mut packages = Vec::new();

  for package in metadata.workspace_packages() {
    let Ok(selected) = proof_target(package);
    let target = match selected {
      Some(target) => target,
      None => continue,
    };

    let found = proof_package(package)?;

    match found {
      Proof::Found => packages.push((package, target)),
      Proof::NotFound => {}
    }
  }

  packages.sort_unstable_by(|(left, _), (right, _)| left.name.cmp(&right.name));

  Ok(packages)
}

fn proof_package(package: &Package) -> Result<Proof, Failure> {
  let directory = package.manifest_path.parent().ok_or_else(|| {
    io::Error::other(format!("package has no source directory: {}", package.name))
  })?;
  let in_source = find_proof(directory.join("src").as_std_path())?;
  Ok(match in_source {
    Proof::Found => Proof::Found,
    Proof::NotFound => find_proof(directory.join("proofs").as_std_path())?,
  })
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
  let mut packages = proof_packages(&metadata)?;
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let (selected, flags): (_, &[_]) = match arguments.split_first() {
    Some((selector, remaining)) => match (selector.to_str(), remaining) {
      (Some("--list"), []) => {
        for (package, _) in packages {
          println!("{}", package.name);
        }

        return Ok(ExitCode::SUCCESS);
      }
      (Some("--all"), forwarded) => (packages, forwarded),
      (Some(_) | None, forwarded) => {
        packages.retain(|(candidate, _)| OsStr::new(candidate.name.as_str()) == selector);
        (packages, forwarded)
      }
    },
    None => (packages, &[]),
  };

  match selected.as_slice() {
    [] => {
      return Err(Box::new(io::Error::other(
        "no matching workspace package with Kani proofs",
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

  (version_status.success())
    .then_some(())
    .ok_or_else(|| Box::new(io::Error::other("cargo kani is unavailable")))?;

  let artifacts = metadata.target_directory.join("kani-laws");
  let mut failed = Vec::new();

  for (package, target) in selected {
    let name = package.name.as_str();
    let directory = package
      .manifest_path
      .parent()
      .ok_or_else(|| io::Error::other(format!("package has no source directory: {name}")))?;
    println!("Kani {name}");
    let Ok(mut command) = Program::Cargo.command();
    command.current_dir(directory.as_std_path()).arg("kani");

    match target {
      ProofTarget::Library => {
        command.arg("--lib");
      }
      ProofTarget::Binary(binary) => {
        command.args(["--bin", &binary.name]);
      }
    }

    command
      .arg("--target-dir")
      .arg(artifacts.as_std_path())
      .args(flags);
    let status = console_program_lifetime::Effect::run(
      console_program_lifetime::wait_for_exit(),
      &mut command,
    )?;

    match status.code() {
      Some(0) => {}
      Some(_) | None => failed.push(name),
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

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
