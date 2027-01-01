#![cfg(all(feature = "threads", not(target_arch = "wasm32")))]

use console_core_number_conversion::checked_index;
use console_core_video_decoding_vp9::Decoder;
use std::io::{Error, ErrorKind};

#[test]
fn the_workers_preserve_picture_order_and_samples_through_flush()
-> Result<(), Box<dyn std::error::Error>> {
  let clip = include_bytes!("../benches/fixtures/scaled-reference.ivf");
  let mut remaining = clip
    .get(32..)
    .ok_or_else(|| Error::from(ErrorKind::UnexpectedEof))?;
  let Ok(mut serial) = Decoder::new();
  let grant = std::num::NonZeroU32::new(4).ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
  let Ok(workers) = console_operating_system_workers::Cores::limited(grant);
  let Ok(mut parallel) = Decoder::with_workers(&workers);
  assert_eq!(parallel.threads(), Ok(4));
  let mut expected = Vec::new();
  let mut actual = Vec::new();

  for timestamp in 0..24 {
    let (packet, rest) = check_timestamp(remaining)?;
    remaining = rest;
    let serial_pictures = serial.decode(packet, timestamp)?;
    let parallel_pictures = parallel.decode(packet, timestamp)?;
    expected.extend(serial_pictures);
    actual.extend(parallel_pictures);
  }

  assert!(remaining.is_empty());
  let Ok(serial_pictures) = serial.flush();
  let Ok(parallel_pictures) = parallel.flush();
  expected.extend(serial_pictures);
  actual.extend(parallel_pictures);

  assert_eq!(expected.len(), 24);
  assert_eq!(actual.len(), expected.len());

  for (seen, wanted) in actual.iter().zip(&expected) {
    assert_eq!(seen.pts, wanted.pts);
    assert_eq!((seen.width, seen.height), (wanted.width, wanted.height));
    assert_eq!(seen.y, wanted.y);
    assert_eq!(seen.u, wanted.u);
    assert_eq!(seen.v, wanted.v);
  }

  Ok(())
}

#[cfg(test)]
fn check_timestamp(remaining: &[u8]) -> Result<(&[u8], &[u8]), Box<dyn std::error::Error>> {
  let (header, data) = remaining
    .split_at_checked(12)
    .ok_or_else(|| Error::from(ErrorKind::UnexpectedEof))?;
  let size = header
    .first_chunk::<4>()
    .ok_or_else(|| Error::from(ErrorKind::InvalidData))?;
  let length = checked_index(u32::from_le_bytes(*size))?;
  let (packet, rest) = data
    .split_at_checked(length)
    .ok_or_else(|| Error::from(ErrorKind::UnexpectedEof))?;
  Ok((packet, rest))
}
