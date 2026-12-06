//! System entropy for host providers that supply random inputs to callers.

use std::cmp::Ordering;
use std::io;

use rustix::io::retry_on_intr;
use rustix::rand::{GetRandomFlags, getrandom};

pub trait Randomness {
  #[doc = "Fill the entire buffer on success. A failure may leave it partially filled."]
  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()>;
}

pub struct SystemRandomness;

impl Randomness for SystemRandomness {
  #[cfg_attr(
    dylint_lib = "explicit077_no_ambient_randomness",
    expect(
      explicit077_no_ambient_randomness,
      reason = "the system provider supplies entropy at the host boundary so callers can pass explicit seeds or bytes inward"
    )
  )]
  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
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
}
