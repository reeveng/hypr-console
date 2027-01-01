//! A picture drawn again at the size it is wanted, from any part of it.
//!
//! A JPEG comes back from its decoder at the smallest of its own sizes that
//! covers what was asked, which is never more than twice that across, so what
//! is left is a short step down -- or, for a picture smaller than the room it
//! is shown in, a step up. A PNG comes back whole, so a screenshot made into a
//! thumbnail is a long step down. All of them are the one filter: each pixel
//! made is the pixels it lies over, weighted by how near their middles are to
//! its own, which is bilinear going up and an average over everything it covers
//! going down, so a picture made smaller never shimmers. It is done across and
//! then down, in whole numbers, the way Pillow does it.
//!
//! The part drawn from is a region, so a square cut from the middle of a
//! sleeve is the same call as the whole of a photograph.
//!
//! It is a crate of its own because the decoders are, and what reads a
//! picture for somebody else -- Orbit's thumbnails, which are a server's and
//! not this desktop's -- wants the step after the decoding without the
//! desktop's way of opening a file. It knows no format: it is handed RGBA.
//!
//! A lossy WebP arrives a row at a time, only the part that is wanted, and
//! [`Scaling`] draws each row across as it comes. What is kept is the rows
//! already drawn across, as wide as the picture being made, and they are
//! drawn down once the last has come, so the arithmetic is the same as for a
//! picture handed over whole.
//!
//! A film's picture arrives as planes -- brightness and two of colour, the
//! colour often half the size -- and colouring every pixel of a frame only to
//! shrink it is most of the cost of playing one. [`scaled_plane`] is the same
//! filter over one plane of single samples, so each plane is drawn at the size
//! it is shown at first, and only the pixels that are shown are coloured.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
extern crate alloc;
use alloc::vec::Vec;
use console_core_geometry::{Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32, toward_zero_u32};

mod chroma;
mod composite;
#[cfg(feature = "std")]
mod cubic;
mod opaque;
pub use chroma::{
  ChromaRounding, MismatchedChromaRows, chroma_2x_rows, upsample_chroma_2x_bilinear,
};
pub use composite::{CompositeSource, SamplingAxis, SourceAlpha, composite_nearest};
#[cfg(feature = "std")]
pub use cubic::{Channels, ResizeError, catmull_rom};
pub use opaque::{ChannelOrder, OpaqueResizeError, resize_opaque, resize_premultiplied};

const WEIGHT_BITS: u32 = 14;

const WHOLE_WEIGHT: f64 = 16384.0;

enum Scanline {
  Visible,
  Clipped,
}

impl From<bool> for Scanline {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Visible,
      false => Self::Clipped,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
  pub rgba: &'a [u8],
  pub width: u32,
  pub region: Rectangle<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane<'a> {
  pub samples: &'a [u8],
  pub stride: u32,
  pub size: Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
  from: u32,
  to: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Taps {
  first: u32,
  weights: Vec<i32>,
}

#[derive(Debug)]
pub struct Scaling {
  width: u32,
  region: Rectangle<u32>,
  made: Size<u32>,
  columns: Vec<Taps>,
  rows: Vec<Taps>,
  narrowed: Vec<[u8; 4]>,
  next: u32,
}

impl Scaling {
  pub fn new(width: u32, region: Rectangle<u32>, to: Size<u32>) -> Result<Scaling, Never> {
    let Ok(columns) = taps(Span {
      from: region.size.width,
      to: to.width,
    });
    let Ok(rows) = taps(Span {
      from: region.size.height,
      to: to.height,
    });

    Ok(Scaling {
      width,
      region,
      made: to,
      columns,
      rows,
      narrowed: Vec::new(),
      next: 0,
    })
  }

  pub fn received(&mut self, rgba: &[u8]) -> Result<(), Never> {
    let Ok(width) = index(self.width);
    let Ok(left) = index(self.region.origin.x);
    let top = self.region.origin.y;
    let bottom = top.within_limits_add(self.region.size.height);

    for line in rgba.as_chunks::<4>().0.chunks_exact(width.max(1)) {
      match Scanline::from((top..bottom).contains(&self.next)) {
        Scanline::Visible => {
          let part = match line.get(left..) {
            Some(part) => part,
            None => &[],
          };

          let Ok(()) = self.received_for_visible(part);
        }
        Scanline::Clipped => {}
      }

      self.next = self.next.within_limits_add(1);
    }

    Ok(())
  }

  fn received_for_visible(&mut self, part: &[[u8; 4]]) -> Result<(), Never> {
    let Ok(start) = index(self.narrowed.len());
    self.narrowed.extend(self.columns.iter().map(|_| [0; 4]));

    match self.narrowed.get_mut(start..) {
      Some(into) => {
        let Ok(()) = horizontally(part, (&self.columns, into));
      }
      None => {}
    }

    Ok(())
  }

  pub fn finished(self) -> Result<Vec<u8>, Never> {
    let Ok(made_width) = index(self.made.width);

    match (self.width, made_width, self.made.height) {
      (0, _, _) | (_, 0, _) | (_, _, 0) => return Ok(Vec::new()),
      (_, _, _) => {}
    }

    let mut made = Vec::new();
    let mut sums: Vec<[i32; 4]> = self.columns.iter().map(|_| [0; 4]).collect();

    for row in &self.rows {
      let Ok(first) = index(row.first);

      sums.fill([0; 4]);

      for (line, weight) in self
        .narrowed
        .chunks(made_width.max(1))
        .skip(first)
        .zip(&row.weights)
      {
        let Ok(()) = Self::finished_for_weight(&mut sums, line, weight);
      }

      for sum in &sums {
        let Ok(pixel) = descaled(*sum);

        made.extend_from_slice(&pixel);
      }
    }

    Ok(made)
  }

  fn finished_for_weight(
    sums: &mut Vec<[i32; 4]>,
    line: &[[u8; 4]],
    weight: &i32,
  ) -> Result<(), Never> {
    for (sum, pixel) in sums.iter_mut().zip(line) {
      let Ok(()) = added(sum, pixel, *weight);
    }

    Ok(())
  }
}

pub fn scaled(source: Source<'_>, to: Size<u32>) -> Result<Vec<u8>, Never> {
  let Ok(mut scaling) = Scaling::new(source.width, source.region, to);
  let Ok(()) = scaling.received(source.rgba);

  scaling.finished()
}

pub fn scaled_plane(plane: Plane<'_>, to: Size<u32>) -> Result<Vec<u8>, Never> {
  let Ok(columns) = taps(Span {
    from: plane.size.width,
    to: to.width,
  });
  let Ok(rows) = taps(Span {
    from: plane.size.height,
    to: to.height,
  });
  let widest = columns
    .iter()
    .map(|column| {
      let Ok(count) = fitted::<_, u32>(column.weights.len());

      count
    })
    .max();

  let widest_3 = match widest {
    Some(widest_2) => widest_2,
    None => 0,
  };

  match (
    plane.stride,
    plane.size.width,
    plane.size.height,
    to.width,
    to.height,
  ) {
    (0, _, _, _, _) | (_, 0, _, _, _) | (_, _, 0, _, _) | (_, _, _, 0, _) | (_, _, _, _, 0) => {
      return Ok(Vec::new());
    }
    (_, _, _, _, _) => {}
  }

  let taps = Both {
    columns: &columns,
    rows: &rows,
  };

  scaled_plane_with_taps(plane, widest_3, taps)
}

fn scaled_plane_with_taps(
  plane: Plane<'_>,
  widest_3: u32,
  taps: Both<'_>,
) -> Result<Vec<u8>, Never> {
  match widest_3 {
    0..=4 => planed::<4>(plane, taps),
    5..=8 => planed::<8>(plane, taps),
    9..=16 => planed::<16>(plane, taps),
    17..=32 => planed::<32>(plane, taps),
    _ => planed::<128>(plane, taps),
  }
}

#[derive(Clone, Copy)]
struct Both<'a> {
  columns: &'a [Taps],
  rows: &'a [Taps],
}

fn planed<const WIDEST: usize>(plane: Plane<'_>, taps: Both<'_>) -> Result<Vec<u8>, Never> {
  let Ok(stride) = index(plane.stride);
  let Ok(wide) = index(plane.size.width);
  let Ok(tall) = index(plane.size.height);

  let lines: Vec<&[u8]> = plane
    .samples
    .chunks(stride.max(1))
    .take(tall)
    .map(|line| match line.get(..wide) {
      Some(line_2) => line_2,
      None => line,
    })
    .collect();

  let across: Vec<(u32, [i32; WIDEST])> = taps
    .columns
    .iter()
    .map(|column| {
      let mut fixed = [0i32; WIDEST];

      for (slot, weight) in fixed.iter_mut().zip(&column.weights) {
        *slot = *weight;
      }

      (column.first, fixed)
    })
    .collect();

  let mut sums: Vec<i32> = lines
    .first()
    .copied()
    .into_iter()
    .flatten()
    .map(|_| 0)
    .collect();
  let mut down: Vec<u8> = sums.iter().map(|_| 0).chain([0; WIDEST]).collect();
  let mut made = Vec::new();

  for row in taps.rows {
    let Ok(()) = apply_vertical_weights(&lines, &mut sums, row);

    for (into, sum) in down.iter_mut().zip(&sums) {
      let Ok(sample) = descaled_one(*sum);

      *into = sample;
    }

    let Ok(()) = apply_horizontal_weights(&across, &down, &mut made);
  }

  Ok(made)
}

fn apply_vertical_weights(lines: &[&[u8]], sums: &mut Vec<i32>, row: &Taps) -> Result<(), Never> {
  let Ok(first) = index(row.first);

  sums.fill(0);

  for (line, weight) in lines.iter().skip(first).zip(&row.weights) {
    for (sum, sample) in sums.iter_mut().zip(line.iter()) {
      *sum = sum.wrapping_add(weight.wrapping_mul(i32::from(*sample)));
    }
  }

  Ok(())
}

fn apply_horizontal_weights<const WIDEST: usize>(
  across: &[(u32, [i32; WIDEST])],
  down: &[u8],
  made: &mut Vec<u8>,
) -> Result<(), Never> {
  for (first_2, weights) in across {
    let Ok(first_3) = index(*first_2);

    let sum = match down.get(first_3..).and_then(<[u8]>::first_chunk::<WIDEST>) {
      Some(window) => window
        .iter()
        .zip(weights)
        .fold(0i32, |sum, (sample, weight)| {
          sum.wrapping_add(weight.wrapping_mul(i32::from(*sample)))
        }),
      None => 0,
    };

    let Ok(sample) = descaled_one(sum);

    made.push(sample);
  }

  Ok(())
}

#[inline(always)]
fn descaled_one(sum: i32) -> Result<u8, Never> {
  let [low, ..] = sum
    .wrapping_add(1i32.wrapping_shl(WEIGHT_BITS.within_limits_subtract(1)))
    .wrapping_shr(WEIGHT_BITS)
    .clamp(0, 255)
    .to_le_bytes();

  Ok(low)
}

fn horizontally(part: &[[u8; 4]], made: (&[Taps], &mut [[u8; 4]])) -> Result<(), Never> {
  let (columns, across) = made;

  for (column, into) in columns.iter().zip(across) {
    let mut sum = [0i32; 4];
    let Ok(first) = index(column.first);

    for (pixel, weight) in part.iter().skip(first).zip(&column.weights) {
      let Ok(()) = added(&mut sum, pixel, *weight);
    }

    let Ok(pixel) = descaled(sum);

    *into = pixel;
  }

  Ok(())
}

fn added(sum: &mut [i32; 4], pixel: &[u8; 4], weight: i32) -> Result<(), Never> {
  for (channel, value) in sum.iter_mut().zip(pixel) {
    *channel = channel.wrapping_add(weight.wrapping_mul(i32::from(*value)));
  }

  Ok(())
}

fn descaled(sum: [i32; 4]) -> Result<[u8; 4], Never> {
  Ok(sum.map(|channel| {
    let Ok(value) = fitted::<i32, u8>(
      channel
        .wrapping_add(1i32.wrapping_shl(WEIGHT_BITS.within_limits_subtract(1)))
        .wrapping_shr(WEIGHT_BITS),
    );

    value
  }))
}

fn taps(span: Span) -> Result<Vec<Taps>, Never> {
  let scale = f64::from(span.from) / f64::from(span.to.max(1));
  let reach = scale.max(1.0);

  Ok(
    (0..span.to)
      .map(|at| {
        let middle = (f64::from(at) + 0.5) * scale;
        let Ok(first) = toward_zero_u32(middle - reach);
        let right = middle + reach;
        let Ok(whole) = toward_zero_u32(right);
        let last = whole.within_limits_add(u32::from(f64::from(whole) < right));
        let last_2 = last.min(span.from);

        let near: Vec<f64> = (first..last_2)
          .map(|source| (1.0 - ((f64::from(source) + 0.5 - middle) / reach).abs()).max(0.0))
          .collect();
        let total: f64 = near.iter().sum();
        let total_2 = match total.partial_cmp(&0.0) {
          Some(core::cmp::Ordering::Greater) => total,
          Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal) | None => 1.0,
        };

        let weights = near
          .iter()
          .map(|weight| {
            let Ok(weight_2) = toward_zero_i32(weight / total_2 * WHOLE_WEIGHT + 0.5);

            weight_2
          })
          .collect();
        Taps { first, weights }
      })
      .collect(),
  )
}
