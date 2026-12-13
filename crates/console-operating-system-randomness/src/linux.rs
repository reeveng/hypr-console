//! Read bounded chunks from the Linux entropy provider.

use std::cmp::Ordering;
use std::io;

use rustix::io::retry_on_intr;
use rustix::rand::{GetRandomFlags, getrandom};

#[cfg_attr(
  dylint_lib = "explicit077_no_ambient_randomness",
  expect(
    explicit077_no_ambient_randomness,
    reason = "the system provider supplies entropy at the host boundary so callers can pass explicit seeds or bytes inward"
  )
)]
pub(super) fn fill(bytes: &mut [u8]) -> io::Result<()> {
  for chunk in bytes.chunks_mut(256) {
    let drawn = retry_on_intr(move || {
      getrandom(&mut *chunk, GetRandomFlags::empty()).map(|count| count.cmp(&chunk.len()))
    });
    let filled = drawn?;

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
