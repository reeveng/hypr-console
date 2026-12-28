//! Borrowed header and payload for newline-delimited, versioned IPC frames.
//!
//! A protocol decides which versions, message codes and serials it accepts.
//! The transport removes the terminating newline before reading a frame.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "std")]
pub mod shared_memory;

pub mod datagram {
  #[derive(Clone, Copy)]
  pub enum Delivery {
    Blocking,
    Nonblocking,
  }
}

use core::fmt;
use core::str::FromStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Protocol<'name>(pub &'name str);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame<'line> {
  pub protocol: Protocol<'line>,
  pub version: u16,
  pub code: u16,
  pub serial: u64,
  pub payload: &'line str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidFrame {
  Protocol,
  MissingField,
  Integer,
}

impl<'line> Frame<'line> {
  pub fn read(line: &'line str, protocol: Protocol<'_>) -> Result<Self, InvalidFrame> {
    let mut words = line.splitn(5, ' ');
    let named = words.next().ok_or(InvalidFrame::Protocol)?;

    let version = Self::read_version(protocol, &mut words, named)?;
    let code = number(words.next())?;
    let serial = number(words.next())?;
    let payload = words.next().ok_or(InvalidFrame::MissingField)?;

    Ok(Self {
      protocol: Protocol(named),
      version,
      code,
      serial,
      payload,
    })
  }

  fn read_version(
    protocol: Protocol<'_>,
    words: &mut core::str::SplitN<'_, char>,
    named: &str,
  ) -> Result<u16, InvalidFrame> {
    (named == protocol.0)
      .then_some(())
      .ok_or(InvalidFrame::Protocol)?;

    number(words.next())
  }
}

impl fmt::Display for Frame<'_> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(
      out,
      "{} {} {} {} {}",
      self.protocol.0, self.version, self.code, self.serial, self.payload
    )
  }
}

fn number<T: FromStr>(word: Option<&str>) -> Result<T, InvalidFrame> {
  let text = word.ok_or(InvalidFrame::MissingField)?;

  text.parse().map_err(|_invalid| InvalidFrame::Integer)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reading_a_frame_keeps_the_payload_verbatim() {
    let header = Frame::read("ipc 1 42 900 a  b ", Protocol("ipc"));

    assert_eq!(
      header,
      Ok(Frame {
        protocol: Protocol("ipc"),
        version: 1,
        code: 42,
        serial: 900,
        payload: "a  b ",
      }),
    );
    assert_eq!(
      Frame::read("ipc 65536 42 900 -", Protocol("ipc")),
      Err(InvalidFrame::Integer),
    );
    assert_eq!(
      Frame::read("other 1 42 900 -", Protocol("ipc")),
      Err(InvalidFrame::Protocol),
    );
  }
}
