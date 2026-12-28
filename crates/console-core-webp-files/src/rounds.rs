//! A lossy picture decoded a band at a time, by as many hands as the caller
//! has.
//!
//! The partitions are one walk through their bits each, so the modes and
//! coefficients of a band can only be read once the band above has been. What
//! comes after reading is not like that: a band is drawn from what was read
//! for it and the line above it as it was drawn, the loop filter smooths a band
//! once it is drawn, and a band is coloured once the band under it has been
//! smoothed, since smoothing moves the three lines above its top edge. Each of
//! those needs only the bands before it, so they are done at once on different
//! bands.
//!
//! A round hands back as tasks the reading of one band, the drawing of the
//! band read the round before, the smoothing of the one drawn the round before
//! that, and the colouring of the band two further up, its luma and chroma
//! apart where they do not read each other. The read is the one piece that
//! cannot be split, so a picture spread across the cores takes about as long
//! as its bits take to read. [`crate::decoded`] does the tasks one after
//! another; [`crate::decoded_spread`] hands them to a function of the
//! caller's, which is where how many threads there are is decided -- never in
//! here.
//!
//! A round is as many rows of macroblocks as keeps what its tasks touch in a
//! core's own cache together. Twice that kept the cores busy for longer
//! stretches, but one core then decoded a photograph a tenth slower, and a
//! single row a round was slower spread, since every round waits for its
//! slowest task.
//!
//! The planes hold a run of bands rather than the picture. Only the bands
//! from the one being coloured to the one being drawn are ever read, so when
//! the drawing reaches the end of what is held, those are moved to the front
//! and the rest is drawn over. A photograph's planes had been most of what its
//! decode took, and every page of them was new memory touched once.
//!
//! A caller that takes the rows as they come names the part of the picture it
//! wants. Only that part is coloured, each row into one row handed straight on,
//! and reading stops at the band under its last row, which is still smoothed
//! because its top edge moves the three lines above it. Columns cannot be
//! dropped from the drawing the same way -- a macroblock is predicted from the
//! one left of it and the one above and to its right, so every one is drawn --
//! but the loop filter leaves alone the macroblocks right of the part.

#[cfg(not(any(feature = "std", test)))]
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;

use core::cmp::Ordering;
#[cfg(feature = "std")]
use std::sync::TryLockError;

use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;

use crate::colours::{self, Chroma, Columns, Luma, Rows};
use crate::drawing::{self, Component, Lines};
use crate::loop_filter::{self, Filter, Plane, Smoothed};
use crate::lossy::{self, Band, Opened, Parsing};
use crate::{WebpError, alpha};

const ROUND: u32 = 4;

const BEHIND: u32 = 4;

const HELD: u32 = 20;

const ABOVE_AN_EDGE: u32 = 4;

pub struct Task<'a> {
  work: TaskSlot<Work<'a>>,
}

#[cfg(feature = "std")]
type TaskSlot<T> = std::sync::Mutex<T>;
#[cfg(not(feature = "std"))]
type TaskSlot<T> = core::cell::RefCell<T>;

pub type Spread<'s> = &'s dyn Fn(&[Task<'_>]) -> Result<(), WebpError>;

pub(crate) trait Reading: Send {
  fn read(&mut self, band: &mut Band, rows: (u32, u32)) -> Result<(), WebpError>;
}

impl Reading for Parsing<'_> {
  fn read(&mut self, band: &mut Band, rows: (u32, u32)) -> Result<(), WebpError> {
    Parsing::read(self, band, rows)
  }
}

enum Work<'a> {
  Read {
    reading: &'a mut (dyn Reading + 'a),
    band: &'a mut Band,
    rows: (u32, u32),
  },
  Transparency {
    chunk: &'a [u8],
    size: Size<u32>,
    alpha: &'a mut Vec<u8>,
  },
  Predicted {
    layer: Component<'a>,
    band: &'a Band,
    rows: (u32, u32),
  },
  Smoothed {
    layer: Smoothed<'a>,
    band: &'a Band,
    smoothing: (Filter, u32, u32),
    rows: (u32, u32),
  },
  Coloured {
    into: Rows<'a>,
    planes: (Luma<'a>, Chroma<'a>, &'a [u8]),
    rows: (Size<u32>, u32, Columns),
  },
}

impl Task<'_> {
  pub fn done(&self) -> Result<(), WebpError> {
    #[cfg(feature = "std")]
    let mut work = match self.work.try_lock() {
      Ok(work) => work,
      Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => {
        return Err(WebpError::Corrupt);
      }
    };
    #[cfg(not(feature = "std"))]
    let mut work = self
      .work
      .try_borrow_mut()
      .map_err(|_busy| WebpError::Corrupt)?;

    match &mut *work {
      Work::Read {
        reading,
        band,
        rows,
      } => reading.read(band, *rows),
      Work::Transparency { chunk, size, alpha } => {
        let decoded = alpha::decoded(chunk, *size)?;

        **alpha = decoded;

        Ok(())
      }
      Work::Predicted { layer, band, rows } => {
        let Ok(()) = drawing::drawn(layer, &band.macroblocks, *rows);

        Ok(())
      }
      Work::Smoothed {
        layer,
        band,
        smoothing,
        rows,
      } => {
        let (filter, columns, reach) = *smoothing;
        let Ok(()) =
          loop_filter::filtered(layer, (filter, &band.smoothings, (columns, reach)), *rows);

        Ok(())
      }
      Work::Coloured { into, planes, rows } => colours::coloured(into, *planes, *rows),
    }
  }
}

pub(crate) fn one_after_another(tasks: &[Task<'_>]) -> Result<(), WebpError> {
  tasks.iter().try_for_each(Task::done)
}

struct Planes {
  luma: Vec<u8>,
  blue: Vec<u8>,
  red: Vec<u8>,
}

struct PlaneBytes {
  luma: u64,
  chroma: u64,
}

impl Planes {
  fn zeroed(PlaneBytes { luma, chroma }: PlaneBytes) -> Result<Self, WebpError> {
    let y = crate::filled(luma, 0u8)?;
    let blue = crate::filled(chroma, 0u8)?;
    let red = crate::filled(chroma, 0u8)?;

    Ok(Self { luma: y, blue, red })
  }
}

struct Decoding<'b> {
  parsing: Parsing<'b>,
  planes: Planes,
  above: Planes,
  bands: [Band; 3],
  rgba: Vec<u8>,
  alpha: Vec<u8>,
  held_from: u32,
}

pub trait Receiver: Send {
  fn received(&mut self, rgba: &[u8]) -> Result<(), Never>;
}

pub(crate) enum Destination<'r> {
  Picture,
  Bands(&'r mut dyn Receiver, Rectangle<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
  size: Size<u32>,
  columns: u32,
  rows: u32,
  bands: u32,
  filter: Filter,
  kept: Rectangle<u32>,
}

struct Carved<'a> {
  coloured: &'a [u8],
  smoothed: &'a mut [u8],
  drawn: &'a mut [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cuts {
  coloured: (u32, u32),
  smoothed: (u32, u32),
  drawn: (u32, u32),
}

fn decoding_layout(
  size: Size<u32>,
  filter: Filter,
  destination: &Destination<'_>,
) -> Result<(Layout, u32), Never> {
  let columns = size.width.div_ceil(16);
  let rows = size.height.div_ceil(16);
  let whole = Rectangle {
    origin: Point { x: 0, y: 0 },
    size,
  };

  let kept = match destination {
    Destination::Picture => whole,
    Destination::Bands(_, kept) => *kept,
  };

  let last_kept = kept
    .origin
    .y
    .within_limits_add(kept.size.height)
    .min(size.height)
    .within_limits_subtract(1);
  let below_the_kept = last_kept
    .wrapping_div(ROUND.within_limits_multiply(16))
    .within_limits_add(2);
  let layout = Layout {
    size,
    columns,
    rows,
    bands: rows.div_ceil(ROUND).min(below_the_kept),
    filter,
    kept,
  };
  let coloured_rows = match destination {
    Destination::Picture => size.height,
    Destination::Bands(_, _) => 1,
  };

  Ok((layout, coloured_rows))
}

pub(crate) fn decoded(
  bitstream: &[u8],
  transparency: Option<&[u8]>,
  drawing: (Spread<'_>, Destination<'_>),
) -> Result<(Size<u32>, Vec<u8>), WebpError> {
  let (spread, mut destination) = drawing;
  let Opened {
    size,
    filter,
    parsing,
  } = lossy::opened(bitstream)?;
  let Ok((layout, coloured_rows)) = decoding_layout(size, filter, &destination);
  let Layout { columns, kept, .. } = layout;
  let macroblocks = u64::from(columns).within_limits_multiply(u64::from(
    layout.bands.min(HELD).within_limits_multiply(ROUND),
  ));
  let luma_area = macroblocks.within_limits_multiply(256);
  let chroma_area = macroblocks.within_limits_multiply(64);
  let luma_line = u64::from(columns).within_limits_multiply(16);
  let chroma_line = u64::from(columns).within_limits_multiply(8);
  let line = u64::from(kept.size.width).within_limits_multiply(4);

  let planes = Planes::zeroed(PlaneBytes {
    luma: luma_area,
    chroma: chroma_area,
  })?;
  let above = Planes::zeroed(PlaneBytes {
    luma: luma_line,
    chroma: chroma_line,
  })?;
  let rgba = crate::filled(u64::from(coloured_rows).within_limits_multiply(line), 0u8)?;
  let mut decoding = Decoding {
    parsing,
    planes,
    above,
    bands: [Band::default(), Band::default(), Band::default()],
    rgba,
    alpha: Vec::new(),
    held_from: 0,
  };

  for round in 0..layout.bands.within_limits_add(BEHIND) {
    let Ok(()) = moved_up(&mut decoding, (layout, round));
    let Ok(tasks) = tasks(
      &mut decoding,
      (layout, round),
      (transparency, &mut destination),
    );

    spread(&tasks)?;
  }

  Ok((size, decoding.rgba))
}

struct CarvedPlanes<'a> {
  luma: Carved<'a>,
  blue: Carved<'a>,
  red: Carved<'a>,
  chroma_origin: u32,
}

fn carve_planes(
  planes: &mut Planes,
  held: (Layout, u32),
  stages: (Option<u32>, Option<u32>, Option<u32>),
) -> Result<CarvedPlanes<'_>, Never> {
  let (layout, held_from) = held;
  let Ok(luma_cuts) = cuts(stages, (layout, 16));
  let Ok(chroma_cuts) = cuts(stages, (layout, 8));
  let luma_stride = layout.columns.within_limits_multiply(16);
  let chroma_stride = layout.columns.within_limits_multiply(8);
  let luma_first = held_from.within_limits_multiply(16);
  let chroma_first = held_from.within_limits_multiply(8);

  let Ok(luma) = carved(&mut planes.luma, (luma_stride, luma_cuts, luma_first));
  let Ok(blue) = carved(&mut planes.blue, (chroma_stride, chroma_cuts, chroma_first));
  let Ok(red) = carved(&mut planes.red, (chroma_stride, chroma_cuts, chroma_first));

  Ok(CarvedPlanes {
    luma,
    blue,
    red,
    chroma_origin: chroma_cuts.coloured.0,
  })
}

fn tasks<'a>(
  decoding: &'a mut Decoding<'_>,
  at: (Layout, u32),
  given: (Option<&'a [u8]>, &'a mut Destination<'_>),
) -> Result<Vec<Task<'a>>, Never> {
  let (layout, round) = at;
  let (transparency, destination) = given;
  let Decoding {
    parsing,
    planes,
    above,
    bands,
    rgba,
    alpha,
    held_from,
  } = decoding;
  let held = held_from.within_limits_multiply(ROUND);
  let Ok(reading) = within(Some(round), layout);
  let Ok(drawing) = within(round.checked_sub(1), layout);
  let Ok(smoothing) = within(round.checked_sub(2), layout);
  let Ok(colouring) = within(round.checked_sub(BEHIND), layout);

  let Ok(CarvedPlanes {
    luma,
    blue,
    red,
    chroma_origin,
  }) = carve_planes(planes, (layout, held), (drawing, smoothing, colouring));

  let [first, second, third] = bands;

  let (read_into, drawn_from, smoothed_from) = match round.wrapping_rem(3) {
    0 => (first, &*third, &*second),
    1 => (second, &*first, &*third),
    _ => (third, &*second, &*first),
  };

  let (alpha_into, alpha_from): (Option<&mut Vec<u8>>, &[u8]) = match round {
    0 => (Some(alpha), &[]),
    _ => (None, alpha.as_slice()),
  };

  let mut work = Vec::new();

  match reading {
    Some(band) => {
      let first_row = band.within_limits_multiply(ROUND);
      let count = layout.rows.within_limits_subtract(first_row).min(ROUND);

      work.push(Work::Read {
        reading: parsing,
        band: read_into,
        rows: (first_row, count),
      });
    }
    None => {}
  }

  match (transparency, alpha_into) {
    (Some(chunk), Some(alpha_2)) => work.push(Work::Transparency {
      chunk,
      size: layout.size,
      alpha: alpha_2,
    }),
    (_, _) => {}
  }

  match drawing {
    Some(band) => {
      let rows = (band.within_limits_multiply(ROUND), layout.columns);

      work.push(Work::Predicted {
        layer: Component::Luma(Lines {
          pixels: luma.drawn,
          above: &mut above.luma,
        }),
        band: drawn_from,
        rows,
      });
      work.push(Work::Predicted {
        layer: Component::Chroma(
          Lines {
            pixels: blue.drawn,
            above: &mut above.blue,
          },
          Lines {
            pixels: red.drawn,
            above: &mut above.red,
          },
        ),
        band: drawn_from,
        rows,
      });
    }
    None => {}
  }

  match (smoothing, layout.filter) {
    (None, _) | (_, Filter::Off) => {}
    (Some(band), filter) => {
      let first_row = band.within_limits_multiply(ROUND);

      let rows = match band {
        0 => (0, 0),
        _ => (first_row, ABOVE_AN_EDGE),
      };

      let right = layout
        .kept
        .origin
        .x
        .within_limits_add(layout.kept.size.width);
      let luma_reach = right.within_limits_add(3).div_ceil(16).min(layout.columns);
      let chroma_reach = right
        .div_ceil(2)
        .within_limits_add(4)
        .div_ceil(8)
        .min(layout.columns);
      let luma_filter = Smoothed::Luma(Plane {
        pixels: luma.smoothed,
        stride: layout.columns.within_limits_multiply(16),
      });

      work.push(Work::Smoothed {
        layer: luma_filter,
        band: smoothed_from,
        smoothing: (filter, layout.columns, luma_reach),
        rows,
      });

      match filter {
        Filter::Normal => {
          let stride = layout.columns.within_limits_multiply(8);
          let chroma = Smoothed::Chroma(
            Plane {
              pixels: blue.smoothed,
              stride,
            },
            Plane {
              pixels: red.smoothed,
              stride,
            },
          );

          work.push(Work::Smoothed {
            layer: chroma,
            band: smoothed_from,
            smoothing: (filter, layout.columns, chroma_reach),
            rows,
          });
        }
        Filter::Off | Filter::Simple => {}
      }
    }
  }

  match colouring {
    Some(band) => {
      let Ok((first_row, _)) = kept_rows(band, layout);
      let Ok(line) = index(layout.kept.size.width.within_limits_multiply(4));
      let Ok(wide) = index(layout.size.width);
      let Ok(round_rows) = index(ROUND.within_limits_multiply(16));
      let Ok(band_at) = index(band);
      let Ok(top) = index(first_row);

      let into = match destination {
        Destination::Picture => match rgba
          .chunks_mut(line.within_limits_multiply(round_rows).max(1))
          .nth(band_at)
        {
          Some(rgba_2) => Rows::Picture(rgba_2),
          None => Rows::Picture(&mut []),
        },
        Destination::Bands(receiver, _) => Rows::Streamed(rgba, &mut **receiver),
      };

      let alpha_4 = match alpha_from.get(top.within_limits_multiply(wide)..) {
        Some(alpha_3) => alpha_3,
        None => &[],
      };

      let columns = Columns {
        left: layout.kept.origin.x,
        width: layout.kept.size.width,
      };

      let luma_plane = Luma {
        pixels: luma.coloured,
        stride: layout.columns.within_limits_multiply(16),
      };
      let chroma = Chroma {
        blue: blue.coloured,
        red: red.coloured,
        stride: layout.columns.within_limits_multiply(8),
        origin: chroma_origin,
      };

      work.push(Work::Coloured {
        into,
        planes: (luma_plane, chroma, alpha_4),
        rows: (layout.size, first_row, columns),
      });
    }
    None => {}
  }

  Ok(
    work
      .into_iter()
      .map(|work_2| Task {
        work: TaskSlot::new(work_2),
      })
      .collect(),
  )
}

fn moved_up(decoding: &mut Decoding<'_>, at: (Layout, u32)) -> Result<(), Never> {
  let (layout, round) = at;

  match round.within_limits_subtract(decoding.held_from).cmp(&HELD) {
    Ordering::Greater => {}
    Ordering::Less | Ordering::Equal => return Ok(()),
  }

  let keep_from = round.within_limits_subtract(BEHIND.within_limits_add(1));
  let dropped = keep_from
    .within_limits_subtract(decoding.held_from)
    .within_limits_multiply(ROUND);
  let planes = &mut decoding.planes;

  for (plane, side) in [
    (planes.luma.as_mut_slice(), 16u32),
    (planes.blue.as_mut_slice(), 8),
    (planes.red.as_mut_slice(), 8),
  ] {
    let Ok(from) = index(
      u64::from(dropped.within_limits_multiply(side))
        .within_limits_multiply(u64::from(layout.columns.within_limits_multiply(side))),
    );

    plane.copy_within(from.min(plane.len()).., 0);
  }

  decoding.held_from = keep_from;

  Ok(())
}

fn kept_rows(band: u32, layout: Layout) -> Result<(u32, u32), Never> {
  let tall = ROUND.within_limits_multiply(16);
  let top = layout.kept.origin.y;
  let bottom = top
    .within_limits_add(layout.kept.size.height)
    .min(layout.size.height);
  let from = band.within_limits_multiply(tall).max(top);
  let to = band
    .within_limits_add(1)
    .within_limits_multiply(tall)
    .min(bottom);

  Ok((from, to.max(from)))
}

fn within(band: Option<u32>, layout: Layout) -> Result<Option<u32>, Never> {
  Ok(band.reject(|placed| *placed >= layout.bands))
}

fn cuts(
  bands: (Option<u32>, Option<u32>, Option<u32>),
  plane: (Layout, u32),
) -> Result<Cuts, Never> {
  let (drawing, smoothing, colouring) = bands;
  let (layout, side) = plane;
  let tall = ROUND.within_limits_multiply(side);
  let lines = layout.rows.within_limits_multiply(side);

  let drawn = match drawing {
    Some(band) => (
      band.within_limits_multiply(tall),
      band
        .within_limits_add(1)
        .within_limits_multiply(tall)
        .min(lines),
    ),
    None => (lines, lines),
  };

  let smoothed = match smoothing {
    Some(band) => (
      band
        .within_limits_multiply(tall)
        .within_limits_subtract(ABOVE_AN_EDGE),
      band
        .within_limits_add(1)
        .within_limits_multiply(tall)
        .min(lines),
    ),
    None => (drawn.0, drawn.0),
  };

  let coloured = match (colouring, side) {
    (Some(band), 16) => {
      let Ok(kept) = kept_rows(band, layout);

      kept
    }
    (Some(band), _) => {
      let Ok((from, to)) = kept_rows(band, layout);

      match to.cmp(&from) {
        Ordering::Greater => (
          from.wrapping_shr(1).within_limits_subtract(1),
          to.within_limits_subtract(1)
            .wrapping_shr(1)
            .within_limits_add(2)
            .min(lines),
        ),
        Ordering::Less | Ordering::Equal => (from.wrapping_shr(1), from.wrapping_shr(1)),
      }
    }
    (None, _) => (smoothed.0, smoothed.0),
  };

  Ok(Cuts {
    coloured,
    smoothed,
    drawn,
  })
}

fn carved(plane: &mut [u8], cutting: (u32, Cuts, u32)) -> Result<Carved<'_>, Never> {
  let (
    stride,
    Cuts {
      coloured,
      smoothed,
      drawn,
    },
    held,
  ) = cutting;
  let line = u64::from(stride);
  let at =
    |line_at: u32| u64::from(line_at.within_limits_subtract(held)).within_limits_multiply(line);
  let Ok(coloured_from) = index(at(coloured.0));
  let Ok(coloured_to) = index(at(coloured.1));
  let Ok(smoothed_from) = index(at(smoothed.0));
  let Ok(smoothed_to) = index(at(smoothed.1));
  let Ok(drawn_from) = index(at(drawn.0));
  let Ok(drawn_to) = index(at(drawn.1));

  let (below, drawing) = plane.split_at_mut(drawn_from.min(plane.len()));

  let drawn_3 = match drawing.get_mut(..drawn_to.within_limits_subtract(drawn_from)) {
    Some(drawn_2) => drawn_2,
    None => &mut [],
  };

  let (above, smoothing) = below.split_at_mut(smoothed_from.min(below.len()));

  let smoothed_3 = match smoothing.get_mut(..smoothed_to.within_limits_subtract(smoothed_from)) {
    Some(smoothed_2) => smoothed_2,
    None => &mut [],
  };

  let coloured_3 = match above.get(coloured_from..coloured_to) {
    Some(coloured_2) => coloured_2,
    None => &[],
  };

  Ok(Carved {
    coloured: coloured_3,
    smoothed: smoothed_3,
    drawn: drawn_3,
  })
}
