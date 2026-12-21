//! Transfer immutable bytes through a file handle shared across processes.

use std::fs::File;
use std::io;

use console_core_state_machine::portable::Effect;

pub struct SealedMemory {
  pub file: File,
  pub length: u64,
}

pub trait SealedMemoryProvider {
  #[doc = "Preserve the order of the chunks and leave the returned handle at offset zero."]
  fn seal(&mut self, name: &str, chunks: &[&[u8]]) -> io::Result<SealedMemory>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn sealed_bytes<'data, Dependency: SealedMemoryProvider>(
  name: &'data str,
  chunks: &'data [&'data [u8]],
) -> impl Effect<SealedMemory, io::Error, Dependency> + 'data {
  move |memory: &mut Dependency| memory.seal(name, chunks)
}
