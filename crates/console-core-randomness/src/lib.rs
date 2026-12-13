//! System entropy for host providers that supply random inputs to callers.

use std::io;

pub trait Randomness {
  #[doc = "Fill the entire buffer on success. A failure may leave it partially filled."]
  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()>;
}

pub struct SystemRandomness;

impl Randomness for SystemRandomness {
  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
    console_operating_system_randomness::fill(bytes)
  }
}
