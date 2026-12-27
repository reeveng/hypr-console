//! The pixels a context is made of, rolled along a row rather than gathered again.
//!
//! A context is a few pixels around the one being decoded, one bit each, and
//! most of them are the neighbours the pixel before had, a column further
//! left. `Neighbourhood` works out once which bits that is true of, for the
//! taps it was given, and a step along a row shifts those and reads only the
//! rest. The taps are written lowest bit first, so a tap is rolled exactly
//! when the one below it is the tap one column to its right, whatever the
//! adaptive pixels were moved to.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use alloc::vec::Vec;

use console_core_computer_concepts::Equality;
use console_core_geometry::Point;
use console_core_never::Never;

use crate::bitmap::Bitmap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
  Decoded,
  Reference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tap {
  pub(crate) source: Source,
  pub(crate) at: Point<i32>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Reference<'a> {
  pub(crate) bitmap: &'a Bitmap,
  pub(crate) shift: Point<i32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Neighbourhood {
  taps: Vec<Tap>,
  keep: u32,
  fresh: Vec<(u32, Tap)>,
}

impl Neighbourhood {
  pub(crate) fn new(taps: Vec<Tap>) -> Result<Neighbourhood, Never> {
    let mut keep = 0u32;
    let mut fresh = Vec::new();
    let lower = core::iter::once(None).chain(taps.iter().map(Some));

    for ((bit, tap), below) in (0u32..).zip(&taps).zip(lower) {
      let shifted_tap = Tap {
        source: tap.source,
        at: Point {
          x: tap.at.x.within_limits_add(1),
          y: tap.at.y,
        },
      };

      match Equality::from(below == Some(&shifted_tap)) {
        Equality::Equal => keep |= 1u32.wrapping_shl(bit),
        Equality::Unequal => fresh.push((bit, *tap)),
      }
    }

    Ok(Neighbourhood { taps, keep, fresh })
  }

  pub(crate) fn first(
    &self,
    at: Point<i32>,
    decoded: &Bitmap,
    reference: Option<&Reference<'_>>,
  ) -> Result<u32, Never> {
    let mut context = 0u32;

    for (bit, tap) in (0u32..).zip(&self.taps) {
      let Ok(pixel) = read(tap, at, decoded, reference);

      context |= pixel.wrapping_shl(bit);
    }

    Ok(context)
  }

  pub(crate) fn next(
    &self,
    previous: u32,
    at: Point<i32>,
    decoded: &Bitmap,
    reference: Option<&Reference<'_>>,
  ) -> Result<u32, Never> {
    let mut context = previous.wrapping_shl(1) & self.keep;

    for (bit, tap) in &self.fresh {
      let Ok(pixel) = read(tap, at, decoded, reference);

      context |= pixel.wrapping_shl(*bit);
    }

    Ok(context)
  }
}

fn read(
  tap: &Tap,
  at: Point<i32>,
  decoded: &Bitmap,
  reference: Option<&Reference<'_>>,
) -> Result<u32, Never> {
  let place = Point {
    x: at.x.within_limits_add(tap.at.x),
    y: at.y.within_limits_add(tap.at.y),
  };

  Ok(match (tap.source, reference) {
    (Source::Decoded, _) => {
      let Ok(pixel) = decoded.get(place);

      u32::from(pixel)
    }
    (Source::Reference, Some(reference_2)) => {
      let moved = Point {
        x: place.x.within_limits_subtract(reference_2.shift.x),
        y: place.y.within_limits_subtract(reference_2.shift.y),
      };
      let Ok(pixel) = reference_2.bitmap.get(moved);

      u32::from(pixel)
    }
    (Source::Reference, None) => 0,
  })
}
