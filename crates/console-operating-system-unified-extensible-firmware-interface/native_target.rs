//! Only targets with a matching trap entry, page tables and context switch
//! can provide native user programs. Keep the compiler target and PE machine
//! together so a host build can never silently embed foreign instructions.

use std::io;

#[derive(Clone, Copy)]
pub struct NativeTarget<'target> {
  pub triple: &'target str,
  machine: u16,
}

impl<'target> NativeTarget<'target> {
  pub fn select(triple: &'target str) -> io::Result<Self> {
    match triple {
      "x86_64-unknown-uefi" => Ok(Self {
        triple,
        machine: 0x8664,
      }),
      _ => Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("no native CPU implementation for {triple}"),
      )),
    }
  }

  pub fn check_header(self, header: &[u8]) -> io::Result<()> {
    match header {
      [b'P', b'E', 0, 0, low, high] if u16::from_le_bytes([*low, *high]) == self.machine => {
        Ok(())
      }
      _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
    }
  }
}
