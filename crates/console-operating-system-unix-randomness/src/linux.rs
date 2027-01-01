//! Read bounded chunks from the Linux entropy provider.

use std::cmp::Ordering;
use std::io;

use rustix::io::retry_on_intr;
use rustix::rand::{GetRandomFlags, getrandom};

fn read_chunk<'a, Count: TryInto<u64>>(
  chunk: &'a mut [u8],
  read: impl FnOnce(&'a mut [u8], GetRandomFlags) -> rustix::io::Result<Count>,
) -> rustix::io::Result<Ordering> {
  let requested = u64::try_from(chunk.len()).map_err(|_| rustix::io::Errno::OVERFLOW)?;
  let filled = read(chunk, GetRandomFlags::empty())?;

  let count = filled.try_into().map_err(|_| rustix::io::Errno::OVERFLOW)?;
  Ok(count.cmp(&requested))
}

pub(super) fn fill(bytes: &mut [u8]) -> io::Result<()> {
  for chunk in bytes.chunks_mut(256) {
    let filled = retry_on_intr(move || read_chunk(&mut *chunk, getrandom))?;

    match filled {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::UnexpectedEof,
          "short system entropy read",
        ));
      }
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn detect_a_short_read_before_accepting_a_uuid() {
    let result = read_chunk(&mut [0; 16], |_, _| Ok(15));
    assert_eq!(result, Ok(Ordering::Less));
  }
}
