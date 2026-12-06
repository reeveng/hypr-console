//! Network fields are read after the packet view has validated its length.

pub(crate) struct NetworkEndian;

impl NetworkEndian {
  #[must_use]
  pub(crate) fn read_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(*bytes.first_chunk().expect("validated two-byte field"))
  }

  #[must_use]
  pub(crate) fn read_u24(bytes: &[u8]) -> u32 {
    let &[first, second, third] = bytes.first_chunk().expect("validated three-byte field");
    u32::from_be_bytes([0, first, second, third])
  }

  #[must_use]
  pub(crate) fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(*bytes.first_chunk().expect("validated four-byte field"))
  }

  #[must_use]
  pub(crate) fn read_i32(bytes: &[u8]) -> i32 {
    i32::from_be_bytes(*bytes.first_chunk().expect("validated four-byte field"))
  }

  pub(crate) fn write_u16(bytes: &mut [u8], value: u16) {
    bytes[..2].copy_from_slice(&value.to_be_bytes());
  }

  pub(crate) fn write_u24(bytes: &mut [u8], value: u32) {
    bytes[..3].copy_from_slice(&value.to_be_bytes()[1..]);
  }

  pub(crate) fn write_u32(bytes: &mut [u8], value: u32) {
    bytes[..4].copy_from_slice(&value.to_be_bytes());
  }

  pub(crate) fn write_i32(bytes: &mut [u8], value: i32) {
    bytes[..4].copy_from_slice(&value.to_be_bytes());
  }
}
