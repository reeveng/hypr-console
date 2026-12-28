//! Q35 bulk-only transport. A successful sector has 40 archive bytes and
//! zero padding. Only accept the status for the command just submitted.

use crate::transfer::Part;
use console_core_never::Never;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Invalid;

pub(super) fn configuration(bytes: &[u8; 32]) -> Result<(), Invalid> {
  let configuration = bytes.get(0..6);
  let interface = bytes.get(9..17);
  let input = bytes.get(18..24);
  let output = bytes.get(25..31);

  match (configuration, interface, input, output) {
    (
      Some([9, 2, 32, 0, 1, 1]),
      Some([9, 4, 0, 0, 2, 8, 6, 80]),
      Some([7, 5, 0x81, 2, 0, 2]),
      Some([7, 5, 2, 2, 0, 2]),
    ) => Ok(()),
    _ => Err(Invalid),
  }
}

pub(super) fn payload(block: &[u8; 512]) -> Result<[u8; 40], Invalid> {
  let (part, padding) = block.split_first_chunk::<40>().ok_or(Invalid)?;
  padding
    .iter()
    .all(|byte| *byte == 0)
    .then_some(*part)
    .ok_or(Invalid)
}

pub(super) enum Request {
  Ready,
  Read(Part),
}

impl Request {
  pub(super) fn wrapper(self, tag: u32) -> Result<[u8; 32], Never> {
    let (length, command) = match self {
      Self::Ready => (0u32, [0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
      Self::Read(part) => {
        let number = match part {
          Part::First => 0,
          Part::Last => 1,
        };
        (512, [0x80, 0, 10, 0x28, 0, 0, 0, 0, number, 0, 0, 1, 0])
      }
    };
    let mut cbw = [0; 32];
    let fields = (*b"USBC")
      .into_iter()
      .chain(tag.to_le_bytes())
      .chain(length.to_le_bytes())
      .chain(command);

    for (place, byte) in cbw.iter_mut().zip(fields) {
      *place = byte;
    }

    Ok(cbw)
  }
}

pub(super) fn status(wrapper: [u8; 13], tag: u32) -> Result<u8, Invalid> {
  match wrapper {
    [
      b'U',
      b'S',
      b'B',
      b'S',
      a,
      b,
      c,
      d,
      0,
      0,
      0,
      0,
      result @ 0..=1,
    ] => (u32::from_le_bytes([a, b, c, d]) == tag)
      .then_some(result)
      .ok_or(Invalid),
    _ => Err(Invalid),
  }
}
