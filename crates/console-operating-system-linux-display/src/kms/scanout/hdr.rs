//! Convert the compositor's sRGB scene to full-range BT.2020 PQ for an
//! XR30 primary plane. Retain the original bytes per slot so damage repair
//! never has to decode a previously converted pixel.
//!
//! The color matrix converts linear Rec.709 to Rec.2020. Each row sums to
//! 2^15, keeping the intermediate values and rounding term within u32.
//! PQ follows SMPTE ST 2084 with a 10,000 cd/m² reference.

use super::DynamicRange;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{index, whole_u32};
use std::cmp::Ordering;
use std::io;

const WHITE_NITS: u16 = 203;
const LEVELS: u32 = 65_535;

pub(super) struct Tables {
  linear: Vec<u32>,
  pq: Vec<u32>,
}

impl Tables {
  pub(super) fn new() -> io::Result<Self> {
    let codes = 0..=u8::MAX;
    let mut linear = Vec::new();
    linear.try_reserve_exact(256).map_err(io::Error::other)?;
    linear.extend(codes.map(|code| {
      let v = f64::from(code) / 255.0;
      let light = match v.partial_cmp(&0.04045) {
        Some(Ordering::Less | Ordering::Equal) => v / 12.92,
        Some(Ordering::Greater) | None => ((v + 0.055) / 1.055).powf(2.4),
      };
      let Ok(value) = whole_u32(light * f64::from(LEVELS));

      value
    }));

    let mut pq = Vec::new();
    pq.try_reserve_exact(65_536).map_err(io::Error::other)?;
    pq.extend((0..=LEVELS).map(|value| {
      let luminance = f64::from(value) * f64::from(WHITE_NITS) / (f64::from(LEVELS) * 10_000.0);
      let p = luminance.powf(2610.0 / 16384.0);
      let encoded =
        ((3424.0 / 4096.0 + 2413.0 / 128.0 * p) / (1.0 + 2392.0 / 128.0 * p)).powf(2523.0 / 32.0);
      let Ok(code) = whole_u32(encoded * 1023.0);

      code
    }));

    Ok(Self { linear, pq })
  }

  fn pixel(&self, [blue_code, green_code, red_code, _]: [u8; 4]) -> io::Result<u32> {
    let decode = |code: u8| {
      let Ok(position) = index(code);

      self
        .linear
        .get(position)
        .copied()
        .ok_or(io::ErrorKind::InvalidData)
    };
    let red = decode(red_code)?;
    let green = decode(green_code)?;
    let blue = decode(blue_code)?;
    let channel = |[red_weight, green_weight, blue_weight]: [u32; 3]| {
      let light = red_weight
        .within_limits_multiply(red)
        .within_limits_add(green_weight.within_limits_multiply(green))
        .within_limits_add(blue_weight.within_limits_multiply(blue))
        .within_limits_add(16_384)
        .wrapping_shr(15);
      let Ok(position) = index(light);

      self
        .pq
        .get(position)
        .copied()
        .ok_or(io::ErrorKind::InvalidData)
    };
    let output_red = channel([20559, 10790, 1419])?;
    let output_green = channel([2264, 30134, 370])?;
    let output_blue = channel([537, 2883, 29348])?;

    Ok(output_red.wrapping_shl(20) | output_green.wrapping_shl(10) | output_blue)
  }
}

#[derive(Default)]
pub(super) struct Staging(Vec<u8>);

impl Staging {
  pub fn paint<Dependency>(
    &mut self,
    tables: &Tables,
    target: &mut [u8],
    dependency: &mut Dependency,
    draw: impl FnOnce(&mut Dependency, &mut [u8]) -> io::Result<()>,
  ) -> io::Result<()> {
    self
      .0
      .try_reserve_exact(target.len().within_limits_subtract(self.0.len()))
      .map_err(io::Error::other)?;
    self.0.resize(target.len(), 0);
    draw(dependency, &mut self.0)?;

    for (source, output) in self
      .0
      .as_chunks::<4>()
      .0
      .iter()
      .zip(target.as_chunks_mut::<4>().0)
    {
      let pixel = tables.pixel(*source)?;
      *output = pixel.to_le_bytes();
    }

    Ok(())
  }
}

#[doc = "Linux HDR output metadata with Type 1 static metadata, PQ transfer, BT.2020 primaries, D65 white, and the trailing padding required by the kernel ABI."]
pub(super) fn metadata() -> Result<[u8; 32], Never> {
  let mut packet = [0; 32];
  let [_, _, _, _, transfer, _, encoded @ ..] = &mut packet;
  *transfer = 2;

  let fields: [u16; 12] = [
    35400, 14600, 8500, 39850, 6550, 2300, 15635, 16450, WHITE_NITS, 1, WHITE_NITS, WHITE_NITS,
  ];
  let (pairs, _) = encoded.as_chunks_mut::<2>();

  for (field, bytes) in fields.into_iter().zip(pairs) {
    *bytes = cfg_select! {
      target_endian = "little" => { field.to_le_bytes() }
      target_endian = "big" => { field.to_be_bytes() }
    };
  }

  Ok(packet)
}

pub(super) fn supported(edid: &[u8]) -> Result<DynamicRange, Never> {
  let (blocks, _) = edid.as_chunks::<128>();
  let (base, extensions, advertised) = match blocks.split_first() {
    Some((base @ [0, 255, 255, 255, 255, 255, 255, 0, .., advertised, _], extensions)) => {
      (base, extensions, *advertised)
    }
    Some(_) | None => return Ok(DynamicRange::Sdr),
  };
  let Ok(sum) = checksum(base);

  match sum {
    0 => {}
    1.. => return Ok(DynamicRange::Sdr),
  }

  advertised_range(extensions, advertised)
}

fn advertised_range(extensions: &[[u8; 128]], advertised: u8) -> Result<DynamicRange, Never> {
  let Ok(limit) = index(advertised);

  for extension in extensions.iter().take(limit) {
    let Ok(range) = extension_range(extension);

    match range {
      DynamicRange::Hdr10 => return Ok(DynamicRange::Hdr10),
      DynamicRange::Sdr => {}
    }
  }

  Ok(DynamicRange::Sdr)
}

fn checksum(block: &[u8; 128]) -> Result<u8, Never> {
  Ok(block.iter().copied().fold(0u8, u8::wrapping_add))
}

const PQ_STATIC_METADATA: u8 = 1;
const BT2020_RGB: u8 = 2;

fn extension_range(block: &[u8; 128]) -> Result<DynamicRange, Never> {
  let [tag, revision, end, _, collection @ .., _] = block;
  let Ok(sum) = checksum(block);
  let last = match (*tag, *revision, *end, sum) {
    (2, 3.., offset @ 4..=127, 0) => offset,
    (_, _, _, _) => return Ok(DynamicRange::Sdr),
  };
  let Ok(length) = index(last.within_limits_subtract(4));

  match collection.get(..length) {
    Some(data) => descriptor_range(data, last),
    None => Ok(DynamicRange::Sdr),
  }
}

fn descriptor_range(mut remaining: &[u8], last: u8) -> Result<DynamicRange, Never> {
  let mut capabilities = 0;

  for _ in 4..last {
    let (&header, rest) = match remaining.split_first() {
      Some(next) => next,
      None => break,
    };
    let Ok(size) = index(header & 31);
    let (payload, next) = match rest.split_at_checked(size) {
      Some(descriptor) => descriptor,
      None => return Ok(DynamicRange::Sdr),
    };
    let Ok(capability) = video_capability(header, payload);
    capabilities |= capability;
    remaining = next;
  }

  dynamic_range(capabilities)
}

fn video_capability(header: u8, payload: &[u8]) -> Result<u8, Never> {
  match (header.wrapping_shr(5), payload) {
    (7, [6, transfer, types, ..]) => Ok(match (transfer & 4, types & 1) {
      (4, 1) => PQ_STATIC_METADATA,
      (_, _) => 0,
    }),
    (7, [5, flags, ..]) => colorimetry(*flags),
    (_, _) => Ok(0),
  }
}

fn colorimetry(flags: u8) -> Result<u8, Never> {
  Ok(match flags & 128 {
    128 => BT2020_RGB,
    _ => 0,
  })
}

fn dynamic_range(capabilities: u8) -> Result<DynamicRange, Never> {
  const HDR10: u8 = PQ_STATIC_METADATA | BT2020_RGB;

  Ok(match capabilities {
    HDR10 => DynamicRange::Hdr10,
    _ => DynamicRange::Sdr,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn white_is_neutral_and_damage_does_not_apply_the_transfer_twice() -> io::Result<()> {
    let tables = Tables::new()?;
    let mut staging = Staging::default();
    let mut pixel = [0; 4];
    staging.paint(&tables, &mut pixel, &mut (), |(), bytes| {
      bytes.fill(255);
      Ok(())
    })?;
    let white = u32::from_le_bytes(pixel);
    let channel = 594_u32;

    assert_eq!(
      white,
      channel.wrapping_shl(20) | channel.wrapping_shl(10) | channel
    );
    staging.paint(&tables, &mut pixel, &mut (), |(), _| Ok(()))?;
    let black = tables.pixel([0; 4])?;
    let Ok([_, _, _, _, transfer, ..]) = metadata();

    assert_eq!(u32::from_le_bytes(pixel), white);
    assert_eq!(black, 0);
    assert_eq!(transfer, 2);

    Ok(())
  }

  fn test_edid(payload: [u8; 12]) -> io::Result<[[u8; 128]; 2]> {
    let mut blocks = [[0u8; 128]; 2];
    let [base, extension] = &mut blocks;
    let header = base
      .first_chunk_mut::<8>()
      .ok_or(io::ErrorKind::InvalidData)?;
    *header = [0, 255, 255, 255, 255, 255, 255, 0];
    let [.., advertised, _] = base;
    *advertised = 1;
    let data = extension
      .first_chunk_mut::<12>()
      .ok_or(io::ErrorKind::InvalidData)?;
    *data = payload;

    for [bytes @ .., checksum_byte] in &mut blocks {
      *checksum_byte = bytes.iter().copied().fold(0u8, u8::wrapping_sub);
    }

    Ok(blocks)
  }

  #[test]
  fn requires_valid_cta_colorimetry_and_pq_static_metadata() -> io::Result<()> {
    let blocks = test_edid([2, 3, 12, 0, 0xe3, 5, 128, 0, 0xe3, 6, 4, 1])?;
    let bytes = blocks.as_flattened();
    let (_, truncated) = bytes.split_last().ok_or(io::ErrorKind::InvalidData)?;
    let without_pq = test_edid([2, 3, 12, 0, 0xe3, 5, 128, 0, 0xe3, 6, 0, 1])?;
    let mut corrupt = without_pq;
    let [_, [_, _, end, _, tag, ..]] = &mut corrupt;
    *end = 127;
    *tag = 255;
    let Ok(full_range) = supported(bytes);
    let Ok(short_range) = supported(truncated);
    let Ok(limited_range) = supported(without_pq.as_flattened());
    let Ok(corrupt_range) = supported(corrupt.as_flattened());

    assert!(matches!(full_range, DynamicRange::Hdr10));
    assert!(matches!(short_range, DynamicRange::Sdr));
    assert!(matches!(limited_range, DynamicRange::Sdr));
    assert!(matches!(corrupt_range, DynamicRange::Sdr));

    Ok(())
  }
}
