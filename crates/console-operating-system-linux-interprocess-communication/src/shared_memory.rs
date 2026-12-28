//! Anonymous Linux files for handing immutable bytes to another process.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

use console_core_interprocess_communication::shared_memory::{
  SealedMemory, SealedMemoryProvider,
};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};

use crate::Effect;

pub struct LocalMemory;

impl LocalMemory {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl SealedMemoryProvider for LocalMemory {
  fn seal(&mut self, name: &str, chunks: &[&[u8]]) -> io::Result<SealedMemory> {
    let descriptor = memfd_create(name, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
    let file = File::from(descriptor);
    let mut length = 0_u64;

    for bytes in chunks {
      let end = Self::seal_for_chunks(length, bytes)?;

      file.write_all_at(bytes, length)?;
      length = end;
    }

    let seals = SealFlags::WRITE | SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL;
    fcntl_add_seals(&file, seals)?;

    Ok(SealedMemory { file, length })
  }
}

impl LocalMemory {
  fn seal_for_chunks(length: u64, bytes: &&[u8]) -> io::Result<u64> {
    let size = u64::try_from(bytes.len()).map_err(|_too_large| io::ErrorKind::FileTooLarge)?;
    let end = length
      .checked_add(size)
      .ok_or(io::ErrorKind::FileTooLarge)?;
    Ok(end)
  }
}
