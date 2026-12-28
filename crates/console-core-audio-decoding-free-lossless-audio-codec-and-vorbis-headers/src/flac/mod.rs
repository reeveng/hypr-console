//! FLAC's metadata and frame-header fields shared by decoders and containers.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_audio_decoding_interfaces::errors::{Result, decode_error};
use console_core_byte_streams::ReadBytes;

pub mod metadata;

pub fn read_coded_number<B: ReadBytes>(src: &mut B) -> std::io::Result<Option<u64>> {
  let first = src.read_u8()?;
  let mut state = u64::from(first);

  let mask: u8 = match first {
    0x00..=0x7f => return Ok(Some(state)),
    0xc0..=0xdf => 0x1f,
    0xe0..=0xef => 0x0f,
    0xf0..=0xf7 => 0x07,
    0xf8..=0xfb => 0x03,
    0xfc..=0xfd => 0x01,
    0xfe => 0x00,
    0x80..=0xbf | 0xff => return Ok(None),
  };

  state &= u64::from(mask);

  read_mask(src, &mut state, mask)
}

fn read_mask<B: ReadBytes>(
  src: &mut B,
  state: &mut u64,
  mask: u8,
) -> std::io::Result<Option<u64>> {
  for _ in 2..mask.leading_zeros() {
    let byte = src.read_u8()?;

    *state = state.wrapping_shl(6) | u64::from(byte & 0x3f);
  }

  Ok(Some(*state))
}

pub fn read_block_size<B: ReadBytes>(encoded: u32, reader: &mut B) -> Result<u16> {
  Ok(match encoded {
    0x1 => 192,
    0x2 => 576,
    0x3 => 1152,
    0x4 => 2304,
    0x5 => 4608,
    0x6 => {
      let size = reader.read_u8()?;

      u16::from(size).within_limits_add(1)
    }
    0x7 => {
      let size = reader.read_be_u16()?;

      match size {
        0xffff => return decode_error("flac: block size not allowed to be greater than 65535"),
        size_2 => size_2.within_limits_add(1),
      }
    }
    0x8 => 256,
    0x9 => 512,
    0xa => 1024,
    0xb => 2048,
    0xc => 4096,
    0xd => 8192,
    0xe => 16384,
    0xf => 32768,
    _ => return decode_error("flac: block size set to reserved value"),
  })
}
