//! Linux storage for personal files and stopped ConsoleOS installations.
//! A generation is a single private, immutable-by-convention file on trusted
//! media. Its trailer checks accidental damage, not media authenticity.
use crate::Effect;
use console_core_checksums::sha256::{self, Sha256};
use console_core_randomness::{Randomness, SystemRandomness};
use console_operating_system_atomic_writes::{LocalFiles, filesystem, run_shared};
use console_operating_system_linux_files::directory::{Directory, Placement};
use console_operating_system_linux_files::selection;
use console_operating_system_linux_files::transactions::{self, EntryIdentity};
use console_program_contract::services::backup::{
  self, Capture, Failure, Receipt, Restoration, Selection, Verification,
};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

mod documents;
mod home;
mod schedule;

pub use documents::DOCUMENT_LIMIT;
pub use home::{Environment, recover};

const MAX_BYTES: u64 = 1 << 40;
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;
const LIMIT: io::ErrorKind = io::ErrorKind::FileTooLarge;

fn random_name() -> io::Result<PathBuf> {
  let mut bytes = [0; 16];
  SystemRandomness.fill(&mut bytes)?;
  Ok(PathBuf::from(format!(
    ".console-stage-{:032x}",
    u128::from_le_bytes(bytes)
  )))
}

fn split(path: &Path) -> io::Result<(&Path, &Path)> {
  let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
  let parent = match path.parent() {
    Some(parent) if !parent.as_os_str().is_empty() => parent,
    _ => Path::new("."),
  };
  Ok((parent, Path::new(name)))
}

fn regular(file: &File, limit: u64) -> io::Result<u64> {
  let info = run_shared(filesystem::file_metadata(), file)?;
  info.is_file().then_some(()).ok_or(INVALID)?;
  (info.len() <= limit)
    .then_some(info.len())
    .ok_or_else(|| LIMIT.into())
}

fn exact(input: &mut dyn Read, length: u64, output: &mut dyn Write) -> io::Result<()> {
  let copied = io::copy(&mut input.take(length), output)?;
  (copied == length)
    .then_some(())
    .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

struct Measuring<W> {
  output: W,
  bytes: u64,
  hash: Sha256,
}

impl<W> Measuring<W> {
  fn new(output: W) -> Self {
    Self {
      output,
      bytes: 0,
      hash: Sha256::default(),
    }
  }

  fn finish(self) -> Receipt {
    let Ok(sha256) = self.hash.finalize();
    Receipt {
      bytes: self.bytes,
      sha256,
    }
  }
}

impl<W: Write> Write for Measuring<W> {
  fn write(&mut self, data: &[u8]) -> io::Result<usize> {
    let size = u64::try_from(data.len()).map_err(|_| LIMIT)?;
    let next = self.bytes.checked_add(size).ok_or(LIMIT)?;
    (next <= MAX_BYTES).then_some(()).ok_or(LIMIT)?;
    self.output.write_all(data)?;
    let Ok(()) = self.hash.update(data);
    self.bytes = next;
    Ok(data.len())
  }

  fn flush(&mut self) -> io::Result<()> {
    self.output.flush()
  }
}

pub struct Archive(File);

impl Archive {
  pub fn open(path: &Path) -> io::Result<Self> {
    let file = selection::direct(path, selection::Purpose::Read)?;
    Self::checked(file)
  }

  fn checked(file: File) -> io::Result<Self> {
    let _length = regular(&file, MAX_BYTES + 32)?;
    Ok(Self(file))
  }

  /// Bound the native provider's allocation to its exact installation layout.
  pub fn load(&mut self, expected: Receipt, destination: &mut [u8]) -> io::Result<()> {
    let length = u64::try_from(destination.len()).map_err(|_| LIMIT)?;
    (length == expected.bytes).then_some(()).ok_or(INVALID)?;
    self.0.rewind()?;
    self.0.read_exact(destination)?;
    let Ok(hash) = sha256::of(destination);
    (hash == expected.sha256)
      .then_some(())
      .ok_or_else(|| INVALID.into())
  }
}

impl Verification for Archive {
  type Error = io::Error;

  fn verify(&mut self) -> io::Result<Receipt> {
    self.0.rewind()?;
    let size = regular(&self.0, MAX_BYTES + 32)?;
    let length = size.checked_sub(32).ok_or(INVALID)?;
    let mut measuring = Measuring::new(io::sink());
    exact(&mut self.0, length, &mut measuring)?;
    let receipt = measuring.finish();
    let mut checksum = [0; 32];
    self.0.read_exact(&mut checksum)?;
    let end = self.0.read(&mut [0])?;
    (end == 0 && checksum == receipt.sha256)
      .then_some(receipt)
      .ok_or_else(|| INVALID.into())
  }
}

struct Pending<'a, F> {
  directory: &'a Directory,
  target: &'a Path,
  stage: PathBuf,
  writer: Option<F>,
  owned: Option<EntryIdentity>,
  authorize: &'a dyn Fn() -> io::Result<()>,
}

impl<F: FnOnce(&mut dyn Write) -> io::Result<()>> Capture for Pending<'_, F> {
  type Error = io::Error;
  type Stage = File;

  fn stage(&mut self) -> io::Result<(File, Receipt)> {
    let mut file = self.directory.create(&self.stage)?;
    self.owned = Some(transactions::file_identity(&file)?);
    let writer = self.writer.take().ok_or(INVALID)?;
    let mut measured = Measuring::new(&mut file);
    writer(&mut measured)?;
    let receipt = measured.finish();
    file.write_all(&receipt.sha256)?;
    run_shared(filesystem::sync_file(), &file)?;
    Ok((file, receipt))
  }

  fn read_back(&mut self, stage: &File) -> io::Result<Receipt> {
    let mut archive = Archive::checked(self.directory.read(&self.stage)?)?;
    same_entry(&archive.0, stage)?;
    archive.verify()
  }

  fn publish(&mut self, stage: File) -> io::Result<()> {
    (self.authorize)()?;
    let reopened = self.directory.read(&self.stage)?;
    same_entry(&reopened, &stage)?;
    self
      .directory
      .place(&self.stage, self.directory, self.target, Placement::Vacant)
  }
}

fn write_generation(
  directory: &Directory,
  target: &Path,
  writer: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<Receipt> {
  authorized_generation(directory, target, &|| Ok(()), writer)
}

fn authorized_generation(
  directory: &Directory,
  target: &Path,
  authorize: &dyn Fn() -> io::Result<()>,
  writer: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<Receipt> {
  let stage = random_name()?;
  let mut pending = Pending {
    directory,
    target,
    stage,
    owned: None,
    writer: Some(writer),
    authorize,
  };
  let result = backup::backup().run(&mut pending);
  if let (Err(_), Some(owner)) = (&result, &pending.owned) {
    cleanup(directory, &pending.stage, owner)?;
  }
  match result {
    Ok(receipt) => Ok(receipt),
    Err(Failure::Provider(error)) => Err(error),
    Err(Failure::Mismatch) => Err(INVALID.into()),
  }
}

fn same_entry(actual: &File, expected: &File) -> io::Result<()> {
  let found = transactions::file_identity(actual)?;
  let original = transactions::file_identity(expected)?;
  (found == original)
    .then_some(())
    .ok_or_else(|| io::Error::from(INVALID))
}

fn cleanup(directory: &Directory, stage: &Path, owner: &EntryIdentity) -> io::Result<()> {
  transactions::remove_if_same_entry(directory.handle(), stage.as_os_str(), owner)?;
  run_shared(filesystem::sync_file(), directory.handle())
}

pub fn store(path: &Path, data: &[u8]) -> io::Result<Receipt> {
  let (parent, name) = split(path)?;
  let directory = Directory::open(parent)?;
  write_generation(&directory, name, |output| output.write_all(data))
}

#[cfg(test)]
mod tests;
