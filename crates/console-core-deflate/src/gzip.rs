//! Bounded decoding of a single RFC 1952 gzip member.
//! Verify the header, CRC-32 and uncompressed size of the first member.
//! Ignore following members and trailing data. Each NUL-terminated header
//! field is limited to 65535 bytes plus its terminator.

use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_bytes::{Cursor, Truncated};
use console_core_checksums::crc32;
use console_core_computer_concepts::{BitMask, Membership};

use crate::DeflateError;

const HEADER_CRC: BitMask<u8> = BitMask(2);
const EXTRA: BitMask<u8> = BitMask(4);
const NAME: BitMask<u8> = BitMask(8);
const COMMENT: BitMask<u8> = BitMask(16);

impl From<Truncated> for DeflateError {
  fn from(_: Truncated) -> Self {
    Self::Truncated
  }
}

pub fn decode_first(bytes: &[u8], limit: u32) -> Result<Vec<u8>, DeflateError> {
  let payload = header(bytes)?;
  let (output, trailer, _rest) = crate::inflate::with_trailer::<8>(payload, limit)?;
  verify_footer(trailer, &output)?;
  Ok(output)
}

fn verify_footer(trailer: &[u8; 8], output: &[u8]) -> Result<(), DeflateError> {
  let Ok(mut footer) = Cursor::new(trailer);
  let expected = footer.u32_le()?;
  let size = footer.u32_le()?;
  let actual_size = u32::try_from(output.len()).map_err(|_too_large| DeflateError::TooLarge)?;
  (size == actual_size)
    .then_some(())
    .ok_or(DeflateError::Corrupt)?;

  let Ok(actual) = crc32::of(output);
  (actual == expected)
    .then_some(())
    .ok_or(DeflateError::ChecksumMismatch)
}

fn header(bytes: &[u8]) -> Result<&[u8], DeflateError> {
  let Ok(mut input) = Cursor::new(bytes);
  let flags = fixed_header(&mut input)?;

  for (flag, field) in [
    (EXTRA, Field::Extra),
    (NAME, Field::Text),
    (COMMENT, Field::Text),
    (HEADER_CRC, Field::Checksum),
  ] {
    let Ok(present) = flags.contains(flag);

    match present {
      Membership::Included => field.read(bytes, &mut input)?,
      Membership::Excluded => {}
    }
  }

  let Ok(payload) = input.rest();
  Ok(payload)
}

fn fixed_header(input: &mut Cursor<'_>) -> Result<BitMask<u8>, DeflateError> {
  let fixed = input.array::<10>()?;

  match fixed {
    [0x1f, 0x8b, 8, flags @ 0..=0x1f, ..] => Ok(BitMask(flags)),
    _invalid_header => Err(DeflateError::Corrupt),
  }
}

enum Field {
  Extra,
  Text,
  Checksum,
}

impl Field {
  fn read(self, bytes: &[u8], input: &mut Cursor<'_>) -> Result<(), DeflateError> {
    match self {
      Self::Extra => {
        let size = input.u16_le()?;
        input.take(u64::from(size))?;
        Ok(())
      }
      Self::Text => skip_text(input),
      Self::Checksum => verify_header(bytes, input),
    }
  }
}

fn skip_text(input: &mut Cursor<'_>) -> Result<(), DeflateError> {
  let Ok(rest) = input.rest();
  let end = rest
    .iter()
    .take(65_536)
    .position(|byte| *byte == 0)
    .map(u16::try_from)
    .ok_or(DeflateError::Corrupt)?;
  let length = end.map_err(|_too_long| DeflateError::Corrupt)?;
  input.take(u64::from(length))?;
  input.byte()?;
  Ok(())
}

fn verify_header(bytes: &[u8], input: &mut Cursor<'_>) -> Result<(), DeflateError> {
  let Ok(rest) = input.rest();
  let header = bytes
    .get(..bytes.len().within_limits_subtract(rest.len()))
    .ok_or(DeflateError::Truncated)?;
  let Ok(crc) = crc32::of(header);
  let [low, high, _, _] = crc.to_le_bytes();
  let expected = input.array::<2>()?;
  (expected == [low, high])
    .then_some(())
    .ok_or(DeflateError::ChecksumMismatch)
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::boxed::Box;

  const HELLO: &[u8] = &[
    0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 0xf3, 0x48, 0xcd, 0xc9, 0xc9, 7, 0, 0x82, 0x89, 0xd1,
    0xf7, 5, 0, 0, 0,
  ];

  #[test]
  fn stops_after_one_verified_member() {
    assert_eq!(decode_first(HELLO, 5), Ok(b"Hello".to_vec()));
    assert_eq!(
      decode_first(&[HELLO, HELLO].concat(), 5),
      Ok(b"Hello".to_vec())
    );
    assert_eq!(
      decode_first(HELLO, 4),
      Err(DeflateError::OutputLimitExceeded)
    );
  }

  #[test]
  fn checks_optional_fields_and_header_crc() -> Result<(), Box<dyn core::error::Error>> {
    let mut member = b"\x1f\x8b\x08\x1f\0\0\0\0\0\x03\x02\0abname\0comment\0".to_vec();
    let Ok(crc) = crc32::of(&member);
    let [low, high, _, _] = crc.to_le_bytes();
    member.extend_from_slice(&[low, high]);
    let payload = HELLO.get(10..).ok_or("missing payload")?;
    member.extend_from_slice(payload);
    assert_eq!(decode_first(&member, 5), Ok(b"Hello".to_vec()));
    let extra = member.get_mut(12).ok_or("missing extra field")?;
    *extra ^= 1;
    assert_eq!(
      decode_first(&member, 5),
      Err(DeflateError::ChecksumMismatch)
    );
    Ok(())
  }

  #[test]
  fn rejects_short_members_and_invalid_headers_or_trailers()
  -> Result<(), Box<dyn core::error::Error>> {
    for (end, _) in HELLO.iter().enumerate() {
      let short = HELLO.get(..end).ok_or("cut outside member")?;
      assert!(matches!(decode_first(short, 5), Err(_incomplete)));
    }

    for (offset, mask) in [(0, 1), (2, 1), (3, 0x20), (17, 1), (21, 1)] {
      let mut member = HELLO.to_vec();
      let byte = member.get_mut(offset).ok_or("offset outside member")?;
      *byte ^= mask;
      assert!(matches!(decode_first(&member, 5), Err(_corrupt)));
    }

    Ok(())
  }
}
