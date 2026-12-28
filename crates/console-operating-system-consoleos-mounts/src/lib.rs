//! Only the exact ConsoleOS v1 layout grants access to the private sectors.
//! The EFI partition starts at sector 2048 and contains 65536 sectors.

#![no_std]
#![forbid(unsafe_code)]

use console_core_computer_concepts::Equality;

#[derive(Debug, PartialEq, Eq)]
pub struct UnknownVolume;

pub fn validate(header: &[u8; 512]) -> Result<(), UnknownVolume> {
  let expected = volume_header()?;

  match Equality::from(*header == expected) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(UnknownVolume),
  }
}

fn volume_header() -> Result<[u8; 512], UnknownVolume> {
  let mut expected = [0; 512];
  let magic = expected.first_chunk_mut().ok_or(UnknownVolume)?;
  *magic = *b"CONSOLE1";
  let tail = expected.get_mut(446..).ok_or(UnknownVolume)?;
  let partition = tail.first_chunk_mut().ok_or(UnknownVolume)?;
  *partition = [
    0, 0xfe, 0xff, 0xff, 0xef, 0xfe, 0xff, 0xff, 0, 8, 0, 0, 0, 0, 1, 0,
  ];
  let signature = expected.last_chunk_mut().ok_or(UnknownVolume)?;
  *signature = [0x55, 0xaa];

  Ok(expected)
}
