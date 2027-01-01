//! Host commands for the native ConsoleOS disk and disposable test machines.
use super::{BoundToParent, Failure, FirmwareImage, Monitor, ovmf, resolver, workspace};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, publish, whole};
use console_core_checksums::sha256::{self, Sha256};
use console_core_never::Never;
use console_operating_system_processes::commands::{COMMAND_BUDGET, capture_command, command_status};
use console_core_randomness::{Randomness, SystemRandomness};
use console_operating_system_temporary_directories::{
  LocalTemporaryDirectories, configured_root, private_under,
};
use console_core_time::Duration;
use console_operating_system::files::transactions;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use serde_json::{Value, json};
#[cfg(test)]
use std::fs;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use console_operating_system_waiting::clock::Instant;

mod acceptance;
mod checks;
mod disk;
mod image;
mod release;
mod scheduling;
#[cfg(test)]
mod tests;
mod vm;
mod window;

type Result<T> = std::result::Result<T, Failure>;
const OUT: &str = "target/consoleos";
const IMAGE: &str = "target/consoleos/consoleos.img";

fn hex(bytes: &[u8]) -> std::result::Result<String, Never> {
  Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn digest(bytes: &[u8]) -> std::result::Result<String, Never> {
  let Ok(hash) = sha256::of(bytes);
  hex(&hash)
}

fn sync(mut file: &File) -> io::Result<()> {
  console_operating_system_atomic_writes::Effect::run(filesystem::sync_file(), &mut file)
}

fn sync_directory(path: &Path) -> io::Result<()> {
  let directory = LocalFiles::run(filesystem::open_read_only(path))?;
  sync(&directory)
}

fn checksum(path: &Path) -> Result<String> {
  let file = LocalFiles::run(filesystem::open_read_only(path))?;
  let mut reader = io::BufReader::with_capacity(65_536, file);
  let hash = console_operating_system_atomic_writes::Effect::run(hash_contents(), &mut reader)?;
  let Ok(bytes) = hash.finalize();
  let Ok(encoded) = hex(&bytes);
  Ok(encoded)
}

#[must_use = "the reader is consumed only when the checksum effect runs"]
fn hash_contents<Reader: io::Read>()
-> impl console_operating_system_atomic_writes::Effect<Sha256, Failure, io::BufReader<Reader>> {
  use console_core_iteration::{Step, iterate};

  |reader: &mut io::BufReader<Reader>| {
    iterate((reader, Sha256::default()), |(input, mut hash)| {
      Ok(match hash_block(input, &mut hash) {
        Ok(Block::Read) => Step::Again((input, hash)),
        Ok(Block::End) => Step::Halt(Ok(hash)),
        Err(error) => Step::Halt(Err(Failure::from(error))),
      })
    })?
  }
}

enum Block {
  Read,
  End,
}

fn hash_block(input: &mut io::BufReader<impl io::Read>, hash: &mut Sha256) -> io::Result<Block> {
  use std::io::BufRead;
  let bytes = input.fill_buf()?;

  match bytes {
    [] => Ok(Block::End),
    [_, ..] => {
      let Ok(()) = hash.update(bytes);
      input.consume(input.buffer().len());
      Ok(Block::Read)
    }
  }
}

fn checked(command: &mut Command) -> Result<()> {
  let limit = Duration::from_secs(7200);
  let status = console_operating_system_processes::Effect::run(command_status(limit), command)?;
  status
    .success()
    .then_some(())
    .ok_or_else(|| Failure::from(format!("{command:?} exited with {status}")))
}

fn temporary<T>(root: &Path, use_dir: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
  let work = LocalTemporaryDirectories::run(private_under(root, "consoleos"))?;
  let result = use_dir(&work);
  LocalFiles::run(filesystem::remove_folder_tree(&work))?;
  result
}

fn scratch<T>(use_dir: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
  let Ok(configured) = LocalTemporaryDirectories::run(configured_root());
  let root = match configured {
    Some(path) => path,
    None => PathBuf::from("target"),
  };
  temporary(&root, use_dir)
}

fn lock(path: &Path) -> Result<File> {
  let file = LocalFiles::run(filesystem::open_user_lock_file(path))?;
  console_operating_system_atomic_writes::Effect::run(filesystem::lock(), &mut &file)?;
  Ok(file)
}

enum Entry {
  Missing,
  Present(std::fs::Metadata),
}

fn entry(path: &Path) -> Result<Entry> {
  match LocalFiles::run(filesystem::link_metadata(path)) {
    Ok(metadata) => Ok(Entry::Present(metadata)),
    Err(error) => match error.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(Entry::Missing),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Failure::from(error)),
    },
  }
}

fn require_absent(path: &Path, reason: &str) -> Result<()> {
  let existing = entry(path)?;

  match existing {
    Entry::Missing => Ok(()),
    Entry::Present(_) => Err(Failure::from(reason.to_owned())),
  }
}

fn ensure_image(path: &Path) -> Result<()> {
  let existing = entry(path)?;

  match existing {
    Entry::Missing => image::build(path, "consoleos"),
    Entry::Present(_) => Ok(()),
  }
}

pub(super) fn run(args: &[String]) -> Result<()> {
  let (name, flags) = args.split_first().ok_or("expected a ConsoleOS command")?;
  LocalFiles::run(filesystem::create_folders(OUT))?;
  dispatch(name, flags, Path::new(IMAGE))
}

fn dispatch(name: &str, flags: &[String], image: &Path) -> Result<()> {
  let arguments: Vec<_> = flags.iter().map(String::as_str).collect();

  match (name, arguments.as_slice()) {
    ("test", _) => vm::disposable(vm::Output::Test, flags),
    ("vm", _) => vm::disposable(vm::Output::Window, flags),
    ("acceptance", _) => acceptance::run(flags),
    ("startup", options) => startup(image, options),
    (operation, options) => installed(operation, options, image),
  }
}

fn startup(image: &Path, options: &[&str]) -> Result<()> {
  match options {
    [] => vm::startup(image),
    ["--prepared"] => vm::firmware::benchmark(image, 3),
    ["--sample", dir] => vm::firmware::sample(Path::new(dir)),
    _ => Err(Failure::from(format!(
      "invalid ConsoleOS startup arguments {options:?}"
    ))),
  }
}

fn installed(name: &str, flags: &[&str], image: &Path) -> Result<()> {
  match (name, flags) {
    ("image", []) => image::build(image, "consoleos"),
    ("verify-build", []) => {
      image::build(image, console_repository::distribution::GENERATION)?;
      image::audit(image)
    }
    ("package", []) => release::package(image),
    ("update-release", []) => release::update(),
    ("verify", []) => image::audit(image),
    ("launch-check", options) => window::latency::run(image, options),
    ("benchmark", []) => checks::benchmark(),
    _ => session(name, flags, image),
  }
}

fn session(name: &str, flags: &[&str], image: &Path) -> Result<()> {
  match (name, flags) {
    (action @ ("backup" | "restore"), [dir, path]) => disk::recovery::run(action, Path::new(dir), Path::new(path)),
    ("prepare", []) => vm::firmware::prebuild(image),
    (
      "boot" | "accounts" | "install" | "update" | "rollback" | "accounts-update"
      | "accounts-rollback",
      [],
    ) => disk::session(name, image),
    ("install", ["accounts"]) => disk::session("accounts-install", image),
    _ => suite(name, flags, image),
  }
}

fn suite(name: &str, flags: &[&str], image: &Path) -> Result<()> {
  match (name, flags) {
    (
      "check" | "accounts-check" | "awake" | "cycles" | "long-run" | "panels" | "checkpoint"
      | "update-check" | "recovery-check",
      [],
    ) => checks::suite(name, image),
    ("suite", [suite, path]) => checks::suite(suite, Path::new(path)),
    ("interrupt", [dir, phase]) => disk::interrupt(Path::new(dir), phase),
    _ => Err(Failure::from(format!(
      "invalid ConsoleOS arguments {name:?} {flags:?}"
    ))),
  }
}
