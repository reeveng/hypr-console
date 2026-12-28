//! A lossless bitstream undone into the pixels it holds.
//!
//! After a byte saying it is one, fourteen bits each for the width and the
//! height less one, a bit saying whether alpha is used and three bits of
//! version, which is nothing. Then the transforms the encoder applied, each
//! at most once, and the picture they were applied to.
//!
//! A picture is pixels, each a literal colour, a copy of pixels already
//! there, or a colour from a small cache of the ones seen lately. They are
//! coded with groups of five prefix codes: one for green, the length of a
//! copy and an entry in the cache, which share an alphabet, and one each for
//! red, blue, alpha and the distance of a copy. The main picture may be cut
//! into blocks with a group each, which group being said by a smaller
//! picture of its own; the smaller pictures, which also carry what each
//! transform needs, have one group for the whole of them.
//!
//! A distance of up to a hundred and twenty is one of the hundred and twenty
//! pixels nearest above and to the left, so it is a place on the plane, not a
//! count back; the rest are a count back less a hundred and twenty.

#[cfg(not(any(feature = "std", test)))]
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

use core::cmp::Ordering;

use console_core_geometry::Size;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

use crate::WebpError;
use console_core_prefix_codes::{Bits, Code, PastTheEnd};

use crate::prefix;
use crate::transforms::{self, Blocks, Palette, Transform};

const SIGNATURE: u8 = 0x2F;

const LITERALS: u32 = 256;

const CODES: u32 = 280;

const DISTANCES: u32 = 40;

const MOST_CACHED: u32 = 11;

const HASH: u32 = 0x1E35_A7BD;

const SIDE: u32 = 0x3FFF;

const PLANE_CODES: u32 = 120;

const GROUP_MOST: u64 = 1 << 15;

const MOST_BYTES: u64 = 1 << 30;

const PLANE: [(i8, u8); 120] = [
  (0, 1),
  (1, 0),
  (1, 1),
  (-1, 1),
  (0, 2),
  (2, 0),
  (1, 2),
  (-1, 2),
  (2, 1),
  (-2, 1),
  (2, 2),
  (-2, 2),
  (0, 3),
  (3, 0),
  (1, 3),
  (-1, 3),
  (3, 1),
  (-3, 1),
  (2, 3),
  (-2, 3),
  (3, 2),
  (-3, 2),
  (0, 4),
  (4, 0),
  (1, 4),
  (-1, 4),
  (4, 1),
  (-4, 1),
  (3, 3),
  (-3, 3),
  (2, 4),
  (-2, 4),
  (4, 2),
  (-4, 2),
  (0, 5),
  (3, 4),
  (-3, 4),
  (4, 3),
  (-4, 3),
  (5, 0),
  (1, 5),
  (-1, 5),
  (5, 1),
  (-5, 1),
  (2, 5),
  (-2, 5),
  (5, 2),
  (-5, 2),
  (4, 4),
  (-4, 4),
  (3, 5),
  (-3, 5),
  (5, 3),
  (-5, 3),
  (0, 6),
  (6, 0),
  (1, 6),
  (-1, 6),
  (6, 1),
  (-6, 1),
  (2, 6),
  (-2, 6),
  (6, 2),
  (-6, 2),
  (4, 5),
  (-4, 5),
  (5, 4),
  (-5, 4),
  (3, 6),
  (-3, 6),
  (6, 3),
  (-6, 3),
  (0, 7),
  (7, 0),
  (1, 7),
  (-1, 7),
  (5, 5),
  (-5, 5),
  (7, 1),
  (-7, 1),
  (4, 6),
  (-4, 6),
  (6, 4),
  (-6, 4),
  (2, 7),
  (-2, 7),
  (7, 2),
  (-7, 2),
  (3, 7),
  (-3, 7),
  (7, 3),
  (-7, 3),
  (5, 6),
  (-5, 6),
  (6, 5),
  (-6, 5),
  (8, 0),
  (4, 7),
  (-4, 7),
  (7, 4),
  (-7, 4),
  (8, 1),
  (8, 2),
  (6, 6),
  (-6, 6),
  (8, 3),
  (5, 7),
  (-5, 7),
  (7, 5),
  (-7, 5),
  (8, 4),
  (6, 7),
  (-6, 7),
  (7, 6),
  (-7, 6),
  (8, 5),
  (7, 7),
  (-7, 7),
  (8, 6),
  (8, 7),
];

struct Group {
  literal: Option<u32>,
  green: Code,
  red: Code,
  blue: Code,
  alpha: Code,
  distance: Code,
}

struct Cache {
  colours: Vec<u32>,
  shift: u32,
}

impl Cache {
  #[inline(always)]
  fn inserted(&mut self, argb: u32) -> Result<(), Never> {
    let Ok(key) = index(argb.wrapping_mul(HASH).wrapping_shr(self.shift));

    match self.colours.get_mut(key) {
      Some(slot) => *slot = argb,
      None => {}
    }

    Ok(())
  }
}

struct Chosen {
  shift: u32,
  columns: u32,
  groups: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
  Going,
  Finished,
}

struct Decoding<'a, 'b> {
  bits: &'b mut Bits<'a>,
  pixels: Vec<u32>,
  at: u32,
  total: u32,
  width: u32,
  x: u32,
  y: u32,
  mask: u32,
  cache: Cache,
  groups: &'b [Group],
  chosen: Option<&'b Chosen>,
  group: &'b Group,
}

pub(crate) fn header(bitstream: &[u8]) -> Result<Size<u32>, WebpError> {
  let [signature, b0, b1, b2, b3] = match bitstream.first_chunk::<5>() {
    Some(header) => *header,
    None => return Err(WebpError::Truncated),
  };

  let fields = u32::from_le_bytes([b0, b1, b2, b3]);
  let width = (fields & SIDE).within_limits_add(1);
  let height = (fields.wrapping_shr(14) & SIDE).within_limits_add(1);

  match (signature, fields.wrapping_shr(29)) {
    (SIGNATURE, 0) => Ok(Size { width, height }),
    (_, _) => Err(WebpError::Corrupt),
  }
}

pub(crate) fn decoded(bitstream: &[u8]) -> Result<(Size<u32>, Vec<u32>), WebpError> {
  let size = header(bitstream)?;

  let rest = match bitstream.get(5..) {
    Some(rest) => rest,
    None => return Err(WebpError::Truncated),
  };

  let pixels = headerless(rest, size)?;

  Ok((size, pixels))
}

pub(crate) fn headerless(bitstream: &[u8], size: Size<u32>) -> Result<Vec<u32>, WebpError> {
  let mut bits = Bits::new(bitstream)?;

  match (coded(&mut bits, size), bits.within()) {
    (Ok(pixels), Ok(())) => Ok(pixels),
    (Err(fault), Ok(())) => Err(fault),
    (_, Err(PastTheEnd)) => Err(WebpError::Truncated),
  }
}

fn coded(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Vec<u32>, WebpError> {
  let (transforms, width) = transforms(bits, size)?;
  let mut pixels = spatially_coded(
    bits,
    Size {
      width,
      height: size.height,
    },
  )?;

  for transform in transforms.iter().rev() {
    let undone = transform.undone(pixels)?;

    pixels = undone;
  }

  Ok(pixels)
}

fn transforms(bits: &mut Bits<'_>, size: Size<u32>) -> Result<(Vec<Transform>, u32), WebpError> {
  let mut transforms = Vec::new();
  let mut width = size.width;
  let mut seen = 0u32;

  for _each_kind_once_and_the_end in 0..5 {
    let more = bits.take(1)?;

    match more {
      1 => {}
      _ => return Ok((transforms, width)),
    }

    let kind = transforms_for_each_kind_once_and_the_end(bits, &mut seen)?;

    let here = Size {
      width,
      height: size.height,
    };

    let transform = match kind {
      0 => {
        let blocks = blocks(bits, here)?;

        Transform::Predictor(blocks)
      }
      1 => {
        let blocks = blocks(bits, here)?;

        Transform::Colour(blocks)
      }
      2 => Transform::SubtractGreen,
      _ => {
        let palette = palette(bits, here)?;

        width = here.width.div_ceil(1u32.wrapping_shl(palette.bits));

        Transform::Indexing(palette)
      }
    };

    transforms.push(transform);
  }

  Err(WebpError::Corrupt)
}

fn transforms_for_each_kind_once_and_the_end(
  bits: &mut Bits<'_>,
  seen: &mut u32,
) -> Result<u32, WebpError> {
  let kind = bits.take(2)?;
  let flag = 1u32.wrapping_shl(kind);

  match *seen & flag {
    0 => *seen |= flag,
    _ => return Err(WebpError::Corrupt),
  }

  Ok(kind)
}

fn blocks(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Blocks, WebpError> {
  let shift = bits.take(3)?;
  let shift_2 = shift.within_limits_add(2);
  let side = 1u32.wrapping_shl(shift_2);
  let columns = size.width.div_ceil(side);
  let data = entropy_coded(
    bits,
    Size {
      width: columns,
      height: size.height.div_ceil(side),
    },
  )?;

  Ok(Blocks {
    shift: shift_2,
    columns,
    size,
    data,
  })
}

fn palette(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Palette, WebpError> {
  let count = bits.take(8)?;
  let count_2 = count.within_limits_add(1);
  let mut colours = entropy_coded(
    bits,
    Size {
      width: count_2,
      height: 1,
    },
  )?;

  let mut before = 0u32;

  for colour in &mut colours {
    let Ok(added) = transforms::added((*colour, before));

    *colour = added;
    before = added;
  }

  colours.resize(256, 0);

  let Ok(packing) = palette_packing(count_2);

  Ok(Palette {
    bits: packing,
    size,
    colours,
  })
}

fn palette_packing(count_2: u32) -> core::result::Result<u32, Never> {
  Ok(match count_2 {
    0..=2 => 3,
    3..=4 => 2,
    5..=16 => 1,
    17.. => 0,
  })
}

fn cache_bits(bits: &mut Bits<'_>) -> Result<u32, WebpError> {
  let cached = bits.take(1)?;

  match cached {
    1 => {}
    _ => return Ok(0),
  }

  let cached_2 = bits.take(4)?;

  cache_bits_with_cached(cached_2)
}

fn cache_bits_with_cached(cached_2: u32) -> Result<u32, WebpError> {
  match cached_2 {
    1..=MOST_CACHED => Ok(cached_2),
    _ => Err(WebpError::Corrupt),
  }
}

fn spatially_coded(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Vec<u32>, WebpError> {
  let (cached, chosen) = spatially_coded_cached(bits, size)?;

  let Ok(count) = spatially_coded_most(&chosen);

  let area = u64::from(size.width)
    .within_limits_multiply(u64::from(size.height))
    .within_limits_multiply(4);

  let needed = u64::from(count)
    .within_limits_multiply(GROUP_MOST)
    .within_limits_add(area);

  match needed.cmp(&MOST_BYTES) {
    Ordering::Less | Ordering::Equal => {}
    Ordering::Greater => return Err(WebpError::TooLarge),
  }

  let mut groups = Vec::new();

  for _group in 0..count {
    let group = group(bits, cached)?;

    groups.push(group);
  }

  pixels(bits, size, cached, (&groups, chosen.as_ref()))
}

fn spatially_coded_cached(
  bits: &mut Bits<'_>,
  size: Size<u32>,
) -> Result<(u32, Option<Chosen>), WebpError> {
  let cached = cache_bits(bits)?;

  let entropy = bits.take(1)?;

  let chosen = match entropy {
    1 => {
      let chosen = chosen(bits, size)?;

      Some(chosen)
    }
    _ => None,
  };
  Ok((cached, chosen))
}

fn spatially_coded_most(chosen: &Option<Chosen>) -> core::result::Result<u32, Never> {
  let most = match chosen {
    Some(chosen_2) => chosen_2.groups.iter().copied().max(),
    None => None,
  };

  Ok(match most {
    Some(most_2) => most_2.within_limits_add(1),
    None => 1,
  })
}

fn chosen(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Chosen, WebpError> {
  let shift = bits.take(3)?;
  let shift_2 = shift.within_limits_add(2);
  let side = 1u32.wrapping_shl(shift_2);
  let columns = size.width.div_ceil(side);
  let mut groups = entropy_coded(
    bits,
    Size {
      width: columns,
      height: size.height.div_ceil(side),
    },
  )?;

  for group in &mut groups {
    *group = group.wrapping_shr(8) & 0xFFFF;
  }

  Ok(Chosen {
    shift: shift_2,
    columns,
    groups,
  })
}

fn entropy_coded(bits: &mut Bits<'_>, size: Size<u32>) -> Result<Vec<u32>, WebpError> {
  let cached = cache_bits(bits)?;
  let group = group(bits, cached)?;

  pixels(bits, size, cached, (&[group], None))
}

fn group(bits: &mut Bits<'_>, cached: u32) -> Result<Group, WebpError> {
  let Ok(cache) = group_cache(cached);

  let green = prefix::read(bits, CODES.within_limits_add(cache))?;
  let red = prefix::read(bits, LITERALS)?;
  let blue = prefix::read(bits, LITERALS)?;
  let alpha = prefix::read(bits, LITERALS)?;
  let distance = prefix::read(bits, DISTANCES)?;
  let Ok(literal) = literal((&red, &blue, &alpha));

  Ok(Group {
    literal,
    green,
    red,
    blue,
    alpha,
    distance,
  })
}

fn group_cache(cached: u32) -> core::result::Result<u32, Never> {
  Ok(match cached {
    0 => 0,
    _ => 1u32.wrapping_shl(cached),
  })
}

fn literal(codes: (&Code, &Code, &Code)) -> Result<Option<u32>, Never> {
  let (red, blue, alpha) = codes;
  let Ok(red_2) = red.only();
  let Ok(blue_2) = blue.only();
  let Ok(alpha_2) = alpha.only();

  Ok(match (red_2, blue_2, alpha_2) {
    (Some(red_3), Some(blue_3), Some(alpha_3)) => Some(
      u32::from(alpha_3).wrapping_shl(24) | u32::from(red_3).wrapping_shl(16) | u32::from(blue_3),
    ),
    (_, _, _) => None,
  })
}

fn pixels(
  bits: &mut Bits<'_>,
  size: Size<u32>,
  cached: u32,
  coded: (&[Group], Option<&Chosen>),
) -> Result<Vec<u32>, WebpError> {
  let (groups, chosen) = coded;

  let first = groups.first().ok_or(WebpError::Corrupt)?;

  let total = size.width.within_limits_multiply(size.height);
  let colours = pixels_colours(cached)?;

  let mask = chosen.map_or(u32::MAX, |chosen_2| {
    1u32.wrapping_shl(chosen_2.shift).wrapping_sub(1)
  });

  let pixels = crate::reserved(u64::from(total))?;
  let mut decoding = Decoding {
    bits,
    pixels,
    at: 0,
    total,
    width: size.width,
    x: 0,
    y: 0,
    mask,
    cache: Cache {
      colours,
      shift: 32u32.within_limits_subtract(cached),
    },
    groups,
    chosen,
    group: first,
  };

  let decoded = pixels_decoded(&mut decoding)?;

  pixels_for_decoded(&decoding, decoded)?;

  Ok(decoding.pixels)
}

fn pixels_colours(cached: u32) -> Result<Vec<u32>, WebpError> {
  let entries = u64::from(1u32.wrapping_shl(cached));

  Ok(match cached {
    0 => Vec::new(),
    1.. => crate::filled(entries, 0u32)?,
  })
}

fn pixels_decoded(
  decoding: &mut Decoding<'_, '_>,
) -> Result<core::result::Result<core::result::Result<(), WebpError>, Endless>, WebpError> {
  let group = decoding.grouped()?;

  decoding.group = group;

  Ok(iterate(decoding, |decoding_2| {
    Ok(match decoding_2.step() {
      Ok(Progress::Going) => Step::Again(decoding_2),
      Ok(Progress::Finished) => Step::Halt(Ok(())),
      Err(fault) => Step::Halt(Err(fault)),
    })
  }))
}

fn pixels_for_decoded(
  decoding: &Decoding<'_, '_>,
  decoded: core::result::Result<core::result::Result<(), WebpError>, Endless>,
) -> Result<(), WebpError> {
  match decoded {
    Ok(decoded_2) => decoded_2?,
    Err(Endless) => return Err(WebpError::Corrupt),
  }

  decoding.bits.within()?;
  Ok(())
}

impl<'b> Decoding<'_, 'b> {
  #[inline(always)]
  fn step(&mut self) -> Result<Progress, WebpError> {
    match self.at.cmp(&self.total) {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => return Ok(Progress::Finished),
    }

    let group = self.group;
    let Ok(()) = self.bits.fill();
    let green = group.green.decoded(self.bits)?;
    let green_2 = u32::from(green);

    match (green_2, group.literal) {
      (0..LITERALS, Some(literal)) => self.pushed(literal | green_2.wrapping_shl(8))?,
      (0..LITERALS, None) => {
        self.step_red(group, green_2)?;
      }
      (LITERALS..CODES, _) => {
        let Ok(long) = extra(self.bits, green_2.within_limits_subtract(LITERALS));
        let Ok(()) = self.bits.fill();
        let code = group.distance.decoded(self.bits)?;
        let Ok(code_2) = extra(self.bits, u32::from(code));
        let Ok(back) = distance((code_2, self.width));

        self.copied((back, long))?;
      }
      (CODES.., _) => {
        self.step_key(green_2)?;
      }
    }

    Ok(Progress::Going)
  }

  #[inline(always)]
  fn step_red(&mut self, group: &Group, green_2: u32) -> Result<(), WebpError> {
    let red = group.red.decoded(self.bits)?;
    let red_2 = u32::from(red);
    let blue = group.blue.decoded(self.bits)?;
    let blue_2 = u32::from(blue);
    let Ok(()) = self.bits.fill();
    let alpha = group.alpha.decoded(self.bits)?;
    let alpha_2 = u32::from(alpha);
    let argb =
      alpha_2.wrapping_shl(24) | red_2.wrapping_shl(16) | green_2.wrapping_shl(8) | blue_2;

    self.pushed(argb)?;
    Ok(())
  }

  #[inline(always)]
  fn step_key(&mut self, green_2: u32) -> Result<(), WebpError> {
    let Ok(key) = index(green_2.within_limits_subtract(CODES));

    let argb = match self.cache.colours.get(key) {
      Some(argb) => *argb,
      None => return Err(WebpError::Corrupt),
    };

    self.pushed(argb)?;
    Ok(())
  }

  #[inline(always)]
  fn pushed(&mut self, argb: u32) -> Result<(), WebpError> {
    self.pixels.push(argb);

    let Ok(()) = self.cache.inserted(argb);

    self.at = self.at.within_limits_add(1);
    self.x = self.x.within_limits_add(1);

    match self.x.cmp(&self.width) {
      Ordering::Equal => {
        self.x = 0;
        self.y = self.y.within_limits_add(1);
        self.bits.within()?;
      }
      Ordering::Less | Ordering::Greater => {}
    }

    match (self.x & self.mask, self.at.cmp(&self.total)) {
      (0, Ordering::Less) => {
        let group = self.grouped()?;

        self.group = group;
      }
      (1.., Ordering::Less) | (_, Ordering::Equal | Ordering::Greater) => {}
    }

    Ok(())
  }

  fn copied(&mut self, reference: (u32, u32)) -> Result<(), WebpError> {
    let (back, long) = reference;

    let from = self.at.checked_sub(back).ok_or(WebpError::Corrupt)?;

    let past = self.copied_past(long)?;

    let Ok(start) = index(from);
    let Ok(end) = index(from.within_limits_add(long));
    let Ok(here) = index(self.at);

    match (back.cmp(&long), back) {
      (Ordering::Equal | Ordering::Greater, _) => self.pixels.extend_from_within(start..end),
      (Ordering::Less, 1) => {
        self.copied_pixels(past)?;
      }
      (Ordering::Less, _) => {
        for step in start..end {
          let argb = match self.pixels.get(step) {
            Some(argb) => *argb,
            None => return Err(WebpError::Corrupt),
          };

          self.pixels.push(argb);
        }
      }
    }

    match (self.cache.colours.first(), self.pixels.get(here..)) {
      (Some(_), Some(copied)) => {
        for argb in copied {
          let Ok(()) = self.cache.inserted(*argb);
        }
      }
      (None, Some(_)) | (Some(_) | None, None) => {}
    }

    let along = self.x.within_limits_add(long);

    let (rows, x) = match (along.checked_div(self.width), along.checked_rem(self.width)) {
      (Some(rows), Some(x)) => (rows, x),
      (None, _) | (_, None) => return Err(WebpError::Corrupt),
    };

    self.at = past;
    self.y = self.y.within_limits_add(rows);
    self.x = x;

    match self.at.cmp(&self.total) {
      Ordering::Less => {
        let group = self.grouped()?;

        self.group = group;
      }
      Ordering::Equal | Ordering::Greater => {}
    }

    Ok(())
  }

  fn copied_past(&mut self, long: u32) -> Result<u32, WebpError> {
    let past = self.at.checked_add(long).ok_or(WebpError::Corrupt)?;

    match past.cmp(&self.total) {
      Ordering::Less | Ordering::Equal => {}
      Ordering::Greater => return Err(WebpError::Corrupt),
    }

    Ok(past)
  }

  fn copied_pixels(&mut self, past: u32) -> Result<(), WebpError> {
    let last = match self.pixels.last() {
      Some(last) => *last,
      None => return Err(WebpError::Corrupt),
    };

    crate::resized(&mut self.pixels, u64::from(past), last)?;
    Ok(())
  }

  #[inline(always)]
  fn grouped(&self) -> Result<&'b Group, WebpError> {
    let named = self.grouped_named()?;

    let Ok(named_2) = index(named);

    match self.groups.get(named_2) {
      Some(group) => Ok(group),
      None => Err(WebpError::Corrupt),
    }
  }

  #[inline(always)]
  fn grouped_named(&self) -> Result<u32, WebpError> {
    Ok(match self.chosen {
      Some(chosen) => {
        let row = self
          .y
          .wrapping_shr(chosen.shift)
          .within_limits_multiply(chosen.columns);
        let Ok(at) = index(row.within_limits_add(self.x.wrapping_shr(chosen.shift)));

        match chosen.groups.get(at) {
          Some(named) => *named,
          None => return Err(WebpError::Corrupt),
        }
      }
      None => 0,
    })
  }
}

#[inline(always)]
fn extra(bits: &mut Bits<'_>, code: u32) -> Result<u32, Never> {
  match code {
    0..4 => Ok(code.within_limits_add(1)),
    4.. => {
      let more = code.within_limits_subtract(2).wrapping_shr(1);
      let offset = (code & 1).within_limits_add(2).wrapping_shl(more);

      let Ok(more_2) = bits.held(more);

      Ok(offset.within_limits_add(more_2).within_limits_add(1))
    }
  }
}

fn distance(coded: (u32, u32)) -> Result<u32, Never> {
  let (code, width) = coded;

  match code.checked_sub(PLANE_CODES.within_limits_add(1)) {
    Some(beyond) => Ok(beyond.within_limits_add(1)),
    None => {
      let Ok(at) = index(code.within_limits_subtract(1));

      let (sideways, rows) = match PLANE.get(at) {
        Some(place) => *place,
        None => (1, 0),
      };

      let back = i64::from(rows)
        .within_limits_multiply(i64::from(width))
        .within_limits_add(i64::from(sideways));
      let Ok(back_2) = fitted::<i64, u32>(back.max(1));

      Ok(back_2)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_nearest_places_on_the_plane_are_above_and_to_the_left() {
    assert_eq!(distance((1, 100)), Ok(100));
    assert_eq!(distance((2, 100)), Ok(1));
    assert_eq!(distance((4, 100)), Ok(99));
    assert_eq!(distance((4, 1)), Ok(1));
    assert_eq!(distance((121, 100)), Ok(1));
    assert_eq!(distance((130, 100)), Ok(10));
  }

  #[test]
  fn the_header_says_the_size_and_that_it_is_lossless() {
    let fourteen_by_three = [SIGNATURE, 13, 0x80, 0, 0];

    assert_eq!(
      header(&fourteen_by_three),
      Ok(Size {
        width: 14,
        height: 3
      })
    );
    assert_eq!(header(&[0x2E, 0, 0, 0, 0]), Err(WebpError::Corrupt));
    assert_eq!(header(&[SIGNATURE, 0, 0, 0, 0x20]), Err(WebpError::Corrupt));
  }
}
