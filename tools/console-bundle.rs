//! Build the common Console executables and each machine profile's executables.
//! Archive them with the commit that supplied the manifest.

#[path = "../crates/console-core-state-machine/src/portable.rs"]
pub mod portable;

#[path = "../crates/console-core-state-machine/src/scope.rs"]
mod scope;

#[path = "../crates/console-core-never/src/never.rs"]
mod never;

pub use never::Never;
use portable::Effect;
use std::collections::BTreeSet;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Output};

type Failure = Box<dyn Error>;

trait BundleServices {
  fn read_manifest(&mut self, at: &Path) -> io::Result<String>;

  fn absolute(&mut self, at: &Path) -> io::Result<PathBuf>;

  fn canonical(&mut self, at: &Path) -> io::Result<PathBuf>;

  fn create_staging(&mut self, at: &Path) -> io::Result<()>;

  fn write_revision(&mut self, staging: &Path, revision: &[u8]) -> io::Result<()>;

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;

  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;
}

struct LocalBundle;

impl BundleServices for LocalBundle {
  fn read_manifest(&mut self, at: &Path) -> io::Result<String> {
    fs::read_to_string(at)
  }

  fn absolute(&mut self, at: &Path) -> io::Result<PathBuf> {
    std::path::absolute(at)
  }

  fn canonical(&mut self, at: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(at)
  }

  fn create_staging(&mut self, at: &Path) -> io::Result<()> {
    fs::create_dir_all(at)
  }

  fn write_revision(&mut self, staging: &Path, revision: &[u8]) -> io::Result<()> {
    write_revision(staging, revision)
  }

  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    command.status()
  }

  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    command.output()
  }
}

enum Tool {
  Git,
  Cargo,
  Console,
  Tar,
  DiskFree,
}

impl Tool {
  fn command(self) -> Result<Command, Never> {
    let executable = match self {
      Self::Git => "git",
      Self::Cargo => "cargo",
      Self::Console => "target/release/console",
      Self::Tar => "tar",
      Self::DiskFree => "df",
    };
    Ok(Command::new(executable))
  }
}

fn main() -> ExitCode {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  match bundle(&arguments).run(&mut LocalBundle) {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("console-bundle: {error}");
      ExitCode::FAILURE
    }
  }
}

fn programs(
  path: &Path,
  desired: impl Fn(&str) -> bool,
  services: &mut impl BundleServices,
) -> Result<BTreeSet<String>, Box<dyn Error>> {
  let manifest = services.read_manifest(path)?;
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
      ([first, rest @ ..], Some(())) => {
        let valid = first.is_ascii_lowercase()
          && rest
            .iter()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));

        match valid.then_some(()) {
          Some(()) => {
            names.insert(entry.to_owned());
          }
          None => {
            return Err(Box::<dyn Error>::from(format!(
              "Invalid executable name {entry:?} in {}",
              path.display()
            )));
          }
        }
      }
    }
  }

  Ok(names)
}

fn checked(command: &mut Command, services: &mut impl BundleServices) -> Result<(), Failure> {
  let status = services.wait(command)?;

  match status.success().then_some(()) {
    Some(()) => Ok(()),
    None => Err(Box::<dyn Error>::from(format!(
      "{command:?} exited with {status}"
    ))),
  }
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "the standalone release builder writes a fresh sibling, syncs it, and renames it over the revision record"
  )
)]
fn write_revision(staging: &Path, revision: &[u8]) -> io::Result<()> {
  let temporary = staging
    .join("revision")
    .with_extension(std::process::id().to_string());
  let file = File::create_new(&temporary)?;
  let published = (|mut revision_file: File| {
    revision_file.write_all(revision)?;
    revision_file.sync_all()?;
    fs::rename(&temporary, staging.join("revision"))
  })(file);

  match published {
    Ok(()) => {
      let directory = File::open(staging)?;
      directory.sync_all()
    }
    Err(fault) => {
      match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(cleanup) => eprintln!("could not remove {}: {cleanup}", temporary.display()),
      }

      Err(fault)
    }
  }
}

#[must_use]
fn bundle<Dependency: BundleServices>(
  arguments: &[std::ffi::OsString],
) -> impl Effect<(), Failure, Dependency> {
  move |services: &mut Dependency| build_bundle(arguments, services)
}

fn build_bundle(
  arguments: &[std::ffi::OsString],
  services: &mut impl BundleServices,
) -> Result<(), Failure> {
  let destination = match arguments {
    [destination] => destination,
    _ => return Err(Failure::from("Usage: console-bundle OUTPUT.tar.gz")),
  };
  let output = services.absolute(Path::new(destination))?;
  let mut names = programs(Path::new("desktop.conf"), |section| section == "[build]", services)?;

  match names.is_empty().then_some(()) {
    Some(()) => return Err("No [build] entries in desktop.conf".into()),
    None => {}
  }

  let machine_programs = programs(
    Path::new("machines.conf"),
    |section| section.ends_with(".build]"),
    services,
  )?;
  names.extend(machine_programs);

  let Ok(mut git) = Tool::Git.command();
  let revision = services.capture(git.args(["rev-parse", "HEAD"]))?;

  match revision.status.success().then_some(()) {
    Some(()) => {}
    None => {
      return Err(Box::<dyn Error>::from(
        "could not resolve the source revision",
      ));
    }
  }

  let Ok(mut build) = Tool::Cargo.command();
  build.env("RUSTFLAGS", "-C target-cpu=x86-64").args([
    "build",
    "--locked",
    "--release",
    "--target-dir",
    "target",
  ]);

  for program in &names {
    build.args(["--bin", program]);
  }

  checked(&mut build, services)?;
  let Ok(mut console) = Tool::Console.command();
  checked(console.arg("--help"), services)?;

  let staging = PathBuf::from("target/console-release");
  services.create_staging(&staging)?;
  services.write_revision(&staging, &revision.stdout)?;

  let staging_path = services.canonical(&staging)?;
  let binaries_path = services.canonical(Path::new("target/release"))?;
  let Ok(mut tar) = Tool::Tar.command();
  tar
    .args(["-czf"])
    .arg(output)
    .arg("--transform=s|^|bin/|;s|^bin/revision$|revision|")
    .arg("-C")
    .arg(staging_path)
    .arg("revision")
    .arg("-C")
    .arg(binaries_path)
    .args(names);
  checked(&mut tar, services)?;
  let Ok(mut disk_free) = Tool::DiskFree.command();
  checked(disk_free.args(["-h", "."]), services)
}
