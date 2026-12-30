//! Perform one bounded transfer with the reader or writer supplied by the program.

#![forbid(unsafe_code)]

use console_core_number_conversion::fixed_index;
use console_core_state_machine::portable::Effect;
use std::io::{self, Write};

#[doc = "Read at most one available chunk. Return WouldBlock when a device has no data yet."]
pub trait Input {
  fn try_read(&mut self, buffer: &mut [u8]) -> io::Result<u64>;
}

impl Input for &[u8] {
  fn try_read(&mut self, buffer: &mut [u8]) -> io::Result<u64> {
    let (chunk, rest) = self
      .split_at_checked(self.len().min(buffer.len()))
      .ok_or(io::ErrorKind::InvalidInput)?;

    for (destination, source) in buffer.iter_mut().zip(chunk) {
      *destination = *source;
    }

    *self = rest;
    let Ok(count) = fixed_index(chunk.len());
    Ok(count)
  }
}

#[doc = "The host supplies a nonblocking or deadline-bound stream. Short reads,"]
#[doc = "partial writes and WouldBlock are returned to the calling machine."]
#[must_use = "this effect does nothing until it is run"]
pub fn read<R: Input + ?Sized>(buffer: &mut [u8]) -> impl Effect<u64, io::Error, R> {
  move |input: &mut R| input.try_read(buffer)
}

#[must_use = "this effect does nothing until it is run"]
pub fn write<W: Write + ?Sized>(bytes: &[u8]) -> impl Effect<u64, io::Error, W> {
  move |output: &mut W| {
    let Ok(count) = output.write(bytes).map(fixed_index)?;
    Ok(count)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_short_destination_leaves_the_unread_suffix_for_the_next_transfer() -> io::Result<()> {
    let mut input = b"abc".as_slice();
    let mut buffer = [0; 2];
    let empty = read(&mut []).run(&mut input)?;
    assert_eq!(empty, 0);
    assert_eq!(input, b"abc");
    let first = read(&mut buffer).run(&mut input)?;
    assert_eq!(first, 2);
    assert_eq!(&buffer, b"ab");
    assert_eq!(input, b"c");
    let last = read(&mut buffer).run(&mut input)?;
    assert_eq!(last, 1);
    assert_eq!(&buffer, b"cb");
    let end = read(&mut buffer).run(&mut input)?;
    assert_eq!(end, 0);
    Ok(())
  }
}
