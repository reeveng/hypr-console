//! A scan: the entropy-coded data after a start-of-scan marker, read a block at
//! a time.
//!
//! A baseline JPEG is one scan, or one per component, and each block in it is
//! whole when it is read: its average, then its other frequencies in zigzag
//! order until an end-of-block says the rest are nothing. Every frequency is
//! read, because the next block starts where this one ends, but only the ones
//! the drawn size needs are kept, and a round of rows of them is handed to
//! [`crate::strips`] to be drawn while the next round is read.
//!
//! A progressive JPEG sends every block several times: the averages first,
//! then bands of frequencies, then the low bits of what was already sent. No
//! block is whole until the last scan, so the frequencies are gathered for
//! every block and drawn once the file ends, a round at a time like a scan.
//! That costs the memory of the whole picture in frequencies, which is why
//! [`crate::frame`] counts it before any of it is taken.
//!
//! A plane is held a round of rows at a time when one scan carries every
//! component, which is how a camera writes one. A file that sends each
//! component in a scan of its own holds every plane whole, because the first
//! component is finished before the last one starts.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

use core::cmp::Ordering;
use core::num::NonZeroU32;

use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

use crate::JpegError;
use crate::assembly::{self, ColorSpace, Paint, Painting};
use crate::bits::Bits;
use crate::exif::Orientation;
use crate::frame::{self, Frame, Layout, Process};
use crate::huffman::{Huffman, Step};
use crate::kept::{self, Prepared, Retained, UNKEPT};
use crate::segments::Tables;
use crate::strips::{self, Beside, Drawing, Read, Reading, Row, Spread};

const LAST: u32 = 63;

const UNGREYED: u8 = 128;

const ZERO_RUN: u32 = 15;

const ROUND: u32 = 32;

pub(crate) struct Image {
  pub(crate) frame: Frame,
  pub(crate) geometry: frame::Geometry,
  pub(crate) planes: Vec<Plane>,
  pub(crate) store: Store,
  pub(crate) painting: Painting,
}

pub(crate) struct Plane {
  pub(crate) samples: Vec<u8>,
  pub(crate) top: u32,
  rows: u32,
  holding: Holding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holding {
  Whole,
  Rolling,
}

pub(crate) enum Store {
  Straight,
  Gathering(Vec<Vec<[i16; 64]>>),
}

pub(crate) struct Source<'s> {
  pub(crate) bytes: &'s [u8],
  pub(crate) at: u32,
  pub(crate) tables: &'s Tables,
  pub(crate) restart: Option<NonZeroU32>,
  pub(crate) adobe: Option<u8>,
  pub(crate) spread: Spread<'s>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Member {
  component: u32,
  dc: u8,
  ac: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Band {
  start: u32,
  end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spectral {
  band: Band,
  low: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
  Sequential,
  DcFirst,
  DcRefine,
  AcFirst,
  AcRefine,
}

pub(crate) struct Scan {
  members: Vec<Member>,
  spectral: Spectral,
  pass: Pass,
}

struct Walk<'d> {
  bits: Bits<'d>,
  predictions: [i32; 4],
  empty_bands: u32,
}

struct Meanwhile<'b> {
  reading: Beside<'b>,
  colors: Option<ColorSpace>,
  band: &'b mut Vec<u8>,
}

struct NextRound<'n, 'r, 'd, 't> {
  walking: &'n mut Walking<'r, 'd, 't>,
  rows: &'n mut Vec<Row>,
}

impl Reading for NextRound<'_, '_, '_, '_> {
  fn read(&mut self) -> Result<(), JpegError> {
    walked(self.walking, self.rows)
  }
}

struct Walking<'r, 'd, 't> {
  walk: Walk<'d>,
  counted: u32,
  reached: u32,
  restart: Option<NonZeroU32>,
  members: &'r [Ready<'t>],
  drawings: &'r [Drawing],
  units: Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Codes<'h> {
  dc: &'h Huffman,
  ac: &'h Huffman,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tools<'t> {
  Sequential {
    codes: Codes<'t>,
    prepared: Box<Prepared>,
  },
  DcFirst {
    dc: &'t Huffman,
  },
  DcRefine,
  AcFirst {
    ac: &'t Huffman,
  },
  AcRefine {
    ac: &'t Huffman,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ready<'t> {
  member: Member,
  layout: Layout,
  tools: Tools<'t>,
}

struct Scanning<'r, 't> {
  members: &'r [Ready<'t>],
  spectral: Spectral,
  colors: Option<ColorSpace>,
}

pub(crate) fn image(
  frame: Frame,
  covering: Size<u32>,
  orientation: Orientation,
  packing: assembly::Packing,
) -> Result<Image, JpegError> {
  let Ok(stored) = orientation.upright(covering);
  let Ok(eighths) = frame::eighths(frame.size, stored);
  let geometry = frame::geometry(&frame, eighths)?;

  frame::affordable(&geometry, frame.process)?;

  let mut gathered = Vec::new();

  for layout in &geometry.layouts {
    let Ok(blocks) =
      index(u64::from(layout.grid.width).within_limits_multiply(u64::from(layout.grid.height)));

    match frame.process {
      Process::Sequential => {}
      Process::Progressive => {
        #[cfg_attr(
          dylint_lib = "explicit088_no_arriving_length",
          expect(
            explicit088_no_arriving_length,
            reason = "frame::affordable includes the coefficient storage of every progressive block in the total before this allocation"
          )
        )]
        let coefficients = vec![[0i16; 64]; blocks];

        gathered.push(coefficients);
      }
    }
  }

  image_with_gathered(frame, orientation, packing, geometry, gathered)
}

fn image_with_gathered(
  frame: Frame,
  orientation: Orientation,
  packing: assembly::Packing,
  geometry: crate::frame::Geometry,
  gathered: Vec<Vec<[i16; 64]>>,
) -> Result<Image, JpegError> {
  let store = match frame.process {
    Process::Sequential => Store::Straight,
    Process::Progressive => Store::Gathering(gathered),
  };

  let Ok(painting) = assembly::painting(&geometry, orientation, packing);

  Ok(Image {
    frame,
    geometry,
    planes: Vec::new(),
    store,
    painting,
  })
}

fn planes(image: &mut Image, holding: Holding) -> Result<(), Never> {
  match image.planes.as_slice() {
    [] => {}
    [_, ..] => return Ok(()),
  }

  for layout in &image.geometry.layouts {
    let Ok(plane) = frame::plane(*layout);
    let Ok(strip) = strip_rows(*layout);

    let rows = match holding {
      Holding::Whole => plane.height,
      Holding::Rolling => ROUND
        .within_limits_add(1)
        .within_limits_multiply(strip)
        .min(plane.height),
    };

    let Ok(area) = index(u64::from(plane.width).within_limits_multiply(u64::from(rows)));

    #[cfg_attr(
      dylint_lib = "explicit088_no_arriving_length",
      expect(
        explicit088_no_arriving_length,
        reason = "frame::affordable includes the full size of every color plane; rows can be the checked full height or a shorter rolling window"
      )
    )]
    let samples = vec![UNGREYED; area];

    image.planes.push(Plane {
      samples,
      top: 0,
      rows,
      holding,
    });
  }

  Ok(())
}

fn strip_rows(layout: Layout) -> Result<u32, Never> {
  Ok(
    layout
      .sampling
      .height
      .within_limits_multiply(layout.drawn.height),
  )
}

fn drawn_rows(image: &Image, units: u32) -> Result<Vec<u32>, Never> {
  Ok(
    image
      .geometry
      .layouts
      .iter()
      .map(|layout| {
        let Ok(strip) = strip_rows(*layout);
        let Ok(plane) = frame::plane(*layout);

        units.within_limits_multiply(strip).min(plane.height)
      })
      .collect(),
  )
}

fn slid(image: &mut Image, ready: &[u32]) -> Result<(), JpegError> {
  let Image {
    geometry,
    planes,
    painting,
    ..
  } = image;
  let painted = painting.colored.cmp(&geometry.output.height);

  for ((plane, layout), ready_2) in planes.iter_mut().zip(&geometry.layouts).zip(ready) {
    let Ok(size) = frame::plane(*layout);
    let Ok(strip) = strip_rows(*layout);
    let Ok((first, _)) = assembly::needed(*layout, painting.colored);

    let keep = match (plane.holding, painted) {
      (Holding::Rolling, Ordering::Less) => first.min(*ready_2).max(plane.top),
      (Holding::Rolling, Ordering::Equal | Ordering::Greater) | (Holding::Whole, _) => continue,
    };

    let Ok(from) = index(
      u64::from(keep.within_limits_subtract(plane.top))
        .within_limits_multiply(u64::from(size.width)),
    );
    let Ok(to) = index(
      u64::from(ready_2.within_limits_subtract(plane.top))
        .within_limits_multiply(u64::from(size.width)),
    );
    let rows = ready_2
      .within_limits_subtract(keep)
      .within_limits_add(ROUND.within_limits_multiply(strip))
      .min(size.height);
    let Ok(room) = index(u64::from(rows).within_limits_multiply(u64::from(size.width)));

    let _retained = plane.samples.get(from..to).ok_or(JpegError::Corrupt)?;
    plane.samples.copy_within(from..to, 0);

    plane.top = keep;

    match plane.rows.cmp(&rows) {
      Ordering::Less => {
        #[cfg_attr(
          dylint_lib = "explicit088_no_arriving_length",
          expect(
            explicit088_no_arriving_length,
            reason = "rows is limited to the plane height and frame::affordable checked the byte count of the full plane before decoding began"
          )
        )]
        plane.samples.resize(room, UNGREYED);
        plane.rows = rows;
      }
      Ordering::Equal | Ordering::Greater => {}
    }
  }

  Ok(())
}

pub(crate) fn scan(payload: &[u8], frame: &Frame) -> Result<Scan, JpegError> {
  let (count, rest) = match payload.split_first() {
    Some((count, rest)) => (*count, rest),
    None => return Err(JpegError::Truncated),
  };

  let Ok(listed) = index(u32::from(count).within_limits_multiply(2));

  let (pairs, tail) = match (count, rest.split_at_checked(listed)) {
    (1..=4, Some(split)) => split,
    (1..=4, None) => return Err(JpegError::Truncated),
    (_, _) => return Err(JpegError::Corrupt),
  };

  scan_with_tail(frame, pairs, tail)
}

fn scan_with_tail(frame: &Frame, pairs: &[u8], tail: &[u8]) -> Result<Scan, JpegError> {
  let (start, end, approximation) = match tail {
    [start, end, approximation, ..] => (u32::from(*start), u32::from(*end), *approximation),
    _ => return Err(JpegError::Truncated),
  };

  let members = members(pairs, frame)?;
  let spectral = Spectral {
    band: Band { start, end },
    low: u32::from(approximation & 0x0F),
  };
  let pass = pass(
    frame.process,
    spectral,
    u32::from(approximation.wrapping_shr(4)),
    &members,
  )?;

  Ok(Scan {
    members,
    spectral,
    pass,
  })
}

fn members(pairs: &[u8], frame: &Frame) -> Result<Vec<Member>, JpegError> {
  let by_id = members_by_id(frame)?;

  let mut members = Vec::new();

  for [selector, tables] in pairs.as_chunks::<2>().0 {
    let Ok(id) = index(*selector);
    let tables_2 = *tables;

    match by_id.get(id) {
      Some(Some(component)) => members.push(Member {
        component: *component,
        dc: tables_2.wrapping_shr(4),
        ac: tables_2 & 0x0F,
      }),
      Some(None) | None => return Err(JpegError::Corrupt),
    }
  }

  Ok(members)
}

fn members_by_id(frame: &Frame) -> Result<[Option<u32>; 256], JpegError> {
  let mut by_id: [Option<u32>; 256] = [None; 256];

  for (at, component) in (0u32..).zip(&frame.components) {
    let Ok(id) = index(component.id);

    match by_id.get_mut(id) {
      Some(slot) => *slot = Some(at),
      None => return Err(JpegError::Corrupt),
    }
  }

  Ok(by_id)
}

fn pass(
  process: Process,
  spectral: Spectral,
  high: u32,
  members: &[Member],
) -> Result<Pass, JpegError> {
  let Spectral { band, low } = spectral;

  match (process, low) {
    (Process::Sequential, _) => Ok(Pass::Sequential),
    (Process::Progressive, 14..) => Err(JpegError::Corrupt),
    (Process::Progressive, 0..=13) => match (band.start, band.end, high) {
      (0, 0, 0) => Ok(Pass::DcFirst),
      (0, 0, _) => Ok(Pass::DcRefine),
      (0, _, _) => Err(JpegError::Corrupt),
      (_, end, _) => match (members, end, band.start.cmp(&end), high) {
        ([_], 0..=LAST, Ordering::Less | Ordering::Equal, 0) => Ok(Pass::AcFirst),
        ([_], 0..=LAST, Ordering::Less | Ordering::Equal, _) => Ok(Pass::AcRefine),
        (_, _, _, _) => Err(JpegError::Corrupt),
      },
    },
  }
}

fn table(held: &[Option<Huffman>; 4], at: u8) -> Result<&Huffman, JpegError> {
  let Ok(at_2) = index(at);

  match held.get(at_2) {
    Some(Some(table)) => Ok(table),
    Some(None) | None => Err(JpegError::Corrupt),
  }
}

fn quantization(tables: &Tables, at: u8) -> Result<&[u16; 64], JpegError> {
  let Ok(at_2) = index(at);

  match tables.quantization.get(at_2) {
    Some(Some(steps)) => Ok(steps),
    Some(None) | None => Err(JpegError::Corrupt),
  }
}

fn ready<'t>(
  source: &Source<'t>,
  image: &Image,
  pass: Pass,
  member: Member,
) -> Result<Ready<'t>, JpegError> {
  let Ok(slot) = index(member.component);

  let (component, layout) = match (
    image.frame.components.get(slot),
    image.geometry.layouts.get(slot),
  ) {
    (Some(component), Some(layout)) => (component, *layout),
    (None, _) | (_, None) => return Err(JpegError::Corrupt),
  };

  let tools = match pass {
    Pass::Sequential => {
      let dc = table(&source.tables.dc, member.dc)?;
      let ac = table(&source.tables.ac, member.ac)?;
      let quantization = quantization(source.tables, component.quantization)?;
      let Ok(prepared) = kept::prepared(quantization, layout.drawn);

      Tools::Sequential {
        codes: Codes { dc, ac },
        prepared: Box::new(prepared),
      }
    }
    Pass::DcFirst => {
      let dc = table(&source.tables.dc, member.dc)?;

      Tools::DcFirst { dc }
    }
    Pass::DcRefine => Tools::DcRefine,
    Pass::AcFirst => {
      let ac = table(&source.tables.ac, member.ac)?;

      Tools::AcFirst { ac }
    }
    Pass::AcRefine => {
      let ac = table(&source.tables.ac, member.ac)?;

      Tools::AcRefine { ac }
    }
  };

  Ok(Ready {
    member,
    layout,
    tools,
  })
}

pub(crate) fn decode(
  source: &Source<'_>,
  image: &mut Image,
  scan: &Scan,
) -> Result<u32, JpegError> {
  let mut members = Vec::new();

  for member in &scan.members {
    let one = ready(source, image, scan.pass, *member)?;

    members.push(one);
  }

  let Ok(units) = decode_units(image, &members);

  let colors = decode_colors(source, image, scan, &members)?;

  let Ok(bits) = Bits::new(source.bytes, source.at);
  let walk = Walk {
    bits,
    predictions: [0; 4],
    empty_bands: 0,
  };
  let scanning = Scanning {
    members: &members,
    spectral: scan.spectral,
    colors,
  };

  let walk_2 = match scan.pass {
    Pass::Sequential => straight(source, image, &scanning, (walk, units))?,
    Pass::DcFirst | Pass::DcRefine | Pass::AcFirst | Pass::AcRefine => {
      spread_out(source, image, &scanning, (walk, units))?
    }
  };

  let Ok(at) = walk_2.bits.at();

  Ok(at)
}

fn decode_units(image: &mut Image, members: &Vec<Ready<'_>>) -> Result<Size<u32>, Never> {
  Ok(match members.as_slice() {
    [only] => only.layout.filled,
    _ => image.geometry.units,
  })
}

fn decode_colors(
  source: &Source<'_>,
  image: &mut Image,
  scan: &Scan,
  members: &[Ready<'_>],
) -> Result<Option<ColorSpace>, JpegError> {
  Ok(match scan.pass {
    Pass::Sequential => held(image, members, source.adobe)?,
    Pass::DcFirst | Pass::DcRefine | Pass::AcFirst | Pass::AcRefine => None,
  })
}

fn held(
  image: &mut Image,
  members: &[Ready<'_>],
  adobe: Option<u8>,
) -> Result<Option<ColorSpace>, JpegError> {
  let holding = match members.len().cmp(&image.frame.components.len()) {
    Ordering::Equal => Holding::Rolling,
    Ordering::Less | Ordering::Greater => Holding::Whole,
  };

  let Ok(()) = planes(image, holding);

  match (image.planes.first().map(|plane| plane.holding), holding) {
    (Some(Holding::Rolling), Holding::Rolling) => held_for_rolling(image, adobe),
    (Some(Holding::Rolling), Holding::Whole) => Err(JpegError::Corrupt),
    (Some(Holding::Whole) | None, Holding::Rolling | Holding::Whole) => Ok(None),
  }
}

fn held_for_rolling(
  image: &mut Image,
  adobe: Option<u8>,
) -> Result<Option<ColorSpace>, JpegError> {
  let colors = assembly::colors(&image.frame, adobe)?;

  Ok(Some(colors))
}

fn painted_round(
  image: &mut Image,
  colors: Option<ColorSpace>,
  units: u32,
  spread: Spread<'_>,
) -> Result<(), JpegError> {
  let colors_3 = match colors {
    Some(colors_2) => colors_2,
    None => return Ok(()),
  };

  let Ok(ready) = drawn_rows(image, units);

  assembly::painted(image, &ready, colors_3, spread)?;

  slid(image, &ready)
}

fn spread_out<'d>(
  source: &Source<'_>,
  image: &mut Image,
  scanning: &Scanning<'_, '_>,
  start: (Walk<'d>, Size<u32>),
) -> Result<Walk<'d>, JpegError> {
  let (mut walk, units) = start;
  let mut counted = 0u32;

  for down in 0..units.height {
    for across in 0..units.width {
      let Ok(()) = restarted(&mut walk, source.restart, counted);

      unit(&mut walk, scanning, image, Point { x: across, y: down })?;

      counted = counted.within_limits_add(1);
    }
  }

  Ok(walk)
}

fn straight<'d>(
  source: &Source<'_>,
  image: &mut Image,
  scanning: &Scanning<'_, '_>,
  start: (Walk<'d>, Size<u32>),
) -> Result<Walk<'d>, JpegError> {
  let (walk, units) = start;
  let Ok(drawings) = drawings(scanning.members);
  let Ok(round) = index(ROUND);
  let mut walking = Walking {
    walk,
    counted: 0,
    reached: 0,
    restart: source.restart,
    members: scanning.members,
    drawings: &drawings,
    units,
  };
  let mut rows: Vec<Row> = Vec::new();
  let mut next: Vec<Row> = Vec::new();

  let mut band = Vec::new();

  walked(&mut walking, &mut rows)?;

  for _round in (0..units.height).step_by(round.max(1)) {
    let drawn = match rows.last() {
      Some(row) => row.y.within_limits_add(1),
      None => return Err(JpegError::Corrupt),
    };

    let meanwhile = Meanwhile {
      reading: &mut NextRound {
        walking: &mut walking,
        rows: &mut next,
      },
      colors: scanning.colors,
      band: &mut band,
    };

    drawn_beside(image, (&rows, &drawings), meanwhile, source.spread)?;

    let Ok(ready) = drawn_rows(image, drawn);

    slid(image, &ready)?;

    core::mem::swap(&mut rows, &mut next);
  }

  painted_round(image, scanning.colors, units.height, source.spread)?;

  Ok(walking.walk)
}

fn drawn_beside(
  image: &mut Image,
  round: (&[Row], &[Drawing]),
  meanwhile: Meanwhile<'_>,
  spread: Spread<'_>,
) -> Result<(), JpegError> {
  let (rows, drawings) = round;

  let first = match rows.first() {
    Some(row) => row.y,
    None => return Ok(()),
  };

  let Ok(before) = drawn_rows(image, first);
  let Ok(cuts) = cuts(image, drawings, first);
  let Image {
    geometry,
    planes,
    painting,
    ..
  } = image;
  let Ok(through) = assembly::through(geometry, &before, painting.colored);
  let mut held = Vec::new();
  let mut below = Vec::new();

  for ((plane, layout), cut) in planes.iter_mut().zip(&geometry.layouts).zip(cuts) {
    let (above, rest) = strips::parted(plane, *layout, cut)?;

    held.push(above);
    below.push(Some(rest));
  }

  let Ok(reading) = strips::beside(meanwhile.reading);
  let mut tasks = vec![reading];

  strips::drawing((rows, drawings), &mut below, &mut tasks)?;

  let painted_through = match meanwhile.colors {
    Some(colors) => {
      assembly::coloring(
        Paint {
          held: &held,
          geometry,
          colors,
          through,
        },
        (&mut *painting, &mut *meanwhile.band),
        &mut tasks,
      )?;
      Some(through)
    }
    None => None,
  };

  spread(&tasks)?;

  drop(tasks);

  drawn_beside_with_painted_through(&meanwhile, spread, geometry, painting, painted_through)
}

fn drawn_beside_with_painted_through(
  meanwhile: &Meanwhile<'_>,
  spread: Spread<'_>,
  geometry: &mut crate::frame::Geometry,
  painting: &mut Painting,
  painted_through: Option<u32>,
) -> Result<(), JpegError> {
  match painted_through {
    Some(row) => assembly::set_down(painting, (meanwhile.band, geometry.output), row, spread),
    None => Ok(()),
  }
}

fn cuts(image: &Image, drawings: &[Drawing], first: u32) -> Result<Vec<Option<u32>>, Never> {
  let mut cuts: Vec<Option<u32>> = image.planes.iter().map(|_| None).collect();

  for drawing in drawings {
    let Ok(slot) = index(drawing.component);

    match cuts.get_mut(slot) {
      Some(cut) => {
        *cut = Some(
          first
            .within_limits_multiply(drawing.each.height)
            .within_limits_multiply(drawing.layout.drawn.height),
        )
      }
      None => {}
    }
  }

  Ok(cuts)
}

fn walked(walking: &mut Walking<'_, '_, '_>, rows: &mut Vec<Row>) -> Result<(), JpegError> {
  let from = walking.reached;
  let until = from.within_limits_add(ROUND).min(walking.units.height);
  let mut spare = core::mem::take(rows);

  for down in from..until {
    let mut row = match spare.pop() {
      Some(row) => row,
      None => Row {
        y: down,
        read: walking.drawings.iter().map(|_| Read::default()).collect(),
      },
    };

    row.y = down;

    for (read, drawing) in row.read.iter_mut().zip(walking.drawings) {
      let Ok(blocks) = index(
        walking
          .units
          .width
          .within_limits_multiply(drawing.each.width)
          .within_limits_multiply(drawing.each.height),
      );
      let Ok(count) = index(drawing.prepared.kept.count);

      read.values.clear();
      read.marks.clear();
      #[cfg_attr(
        dylint_lib = "explicit088_no_arriving_length",
        expect(
          explicit088_no_arriving_length,
          reason = "one MCU row has a width derived from the validated 16-bit frame dimensions and sampling factors; count is limited to the 64 coefficients in a block"
        )
      )]
      read.values.resize(blocks.within_limits_multiply(count), 0);
    }

    walked_for_down(walking, &mut row)?;

    rows.push(row);
  }

  walking.reached = until;

  Ok(())
}

fn walked_for_down(walking: &mut Walking<'_, '_, '_>, row: &mut Row) -> Result<(), JpegError> {
  for _across in 0..walking.units.width {
    let Ok(()) = restarted(&mut walking.walk, walking.restart, walking.counted);

    straight_unit(&mut walking.walk, walking.members, row)?;

    walking.counted = walking.counted.within_limits_add(1);
  }

  Ok(())
}

#[inline(always)]
fn straight_unit(
  walk: &mut Walk<'_>,
  members: &[Ready<'_>],
  row: &mut Row,
) -> Result<(), JpegError> {
  for (ready, read) in members.iter().zip(row.read.iter_mut()) {
    let Ok(each) = each(members, ready);

    let (codes, prepared) = match &ready.tools {
      Tools::Sequential { codes, prepared } => (*codes, prepared),
      Tools::DcFirst { .. }
      | Tools::DcRefine
      | Tools::AcFirst { .. }
      | Tools::AcRefine { .. } => return Err(JpegError::Corrupt),
    };

    for _block in 0..each.width.within_limits_multiply(each.height) {
      sequential(walk, (codes, prepared), ready.member.component, read)?;
    }
  }

  Ok(())
}

fn each(members: &[Ready<'_>], ready: &Ready<'_>) -> Result<Size<u32>, Never> {
  Ok(match members {
    [_] => Size {
      width: 1,
      height: 1,
    },
    _ => ready.layout.sampling,
  })
}

fn drawings(members: &[Ready<'_>]) -> Result<Vec<Drawing>, Never> {
  Ok(
    members
      .iter()
      .flat_map(|ready| match &ready.tools {
        Tools::Sequential { prepared, .. } => {
          let Ok(each) = each(members, ready);

          Some(Drawing {
            component: ready.member.component,
            layout: ready.layout,
            each,
            prepared: **prepared,
          })
        }
        Tools::DcFirst { .. }
        | Tools::DcRefine
        | Tools::AcFirst { .. }
        | Tools::AcRefine { .. } => None,
      })
      .collect(),
  )
}

#[inline(always)]
fn restarted(
  walk: &mut Walk<'_>,
  interval: Option<NonZeroU32>,
  counted: u32,
) -> Result<(), Never> {
  let due = match interval {
    Some(interval_2) => counted.checked_rem(interval_2.get()),
    None => None,
  };

  match (counted, due) {
    (1.., Some(0)) => {
      let Ok(()) = walk.bits.restart();

      walk.predictions = [0; 4];
      walk.empty_bands = 0;
    }
    (_, Some(_) | None) => {}
  }

  Ok(())
}

fn unit(
  walk: &mut Walk<'_>,
  scanning: &Scanning<'_, '_>,
  image: &mut Image,
  at: Point<u32>,
) -> Result<(), JpegError> {
  for ready in scanning.members {
    let Ok(each) = each(scanning.members, ready);

    for down in 0..each.height {
      for across in 0..each.width {
        let block = Point {
          x: at
            .x
            .within_limits_multiply(each.width)
            .within_limits_add(across),
          y: at
            .y
            .within_limits_multiply(each.height)
            .within_limits_add(down),
        };

        one_block(walk, scanning, image, (ready, block))?;
      }
    }
  }

  Ok(())
}

fn one_block(
  walk: &mut Walk<'_>,
  scanning: &Scanning<'_, '_>,
  image: &mut Image,
  placed: (&Ready<'_>, Point<u32>),
) -> Result<(), JpegError> {
  let (ready, block) = placed;
  let component = ready.member.component;
  let low = scanning.spectral.low;

  match &ready.tools {
    Tools::Sequential { .. } => Err(JpegError::Corrupt),
    Tools::DcFirst { dc } => {
      let coefficients = gathered(image, ready, block)?;

      dc_first(walk, dc, coefficients, (component, low))
    }
    Tools::DcRefine => {
      let coefficients = gathered(image, ready, block)?;
      let Ok(()) = dc_refine(walk, coefficients, low);

      Ok(())
    }
    Tools::AcFirst { ac } => {
      let coefficients = gathered(image, ready, block)?;

      ac_first(walk, ac, coefficients, scanning.spectral)
    }
    Tools::AcRefine { ac } => {
      let coefficients = gathered(image, ready, block)?;

      ac_refine(walk, ac, coefficients, scanning.spectral)
    }
  }
}

fn gathered<'i>(
  image: &'i mut Image,
  ready: &Ready<'_>,
  block: Point<u32>,
) -> Result<&'i mut [i16; 64], JpegError> {
  let Ok(slot) = index(ready.member.component);
  let at = block
    .y
    .within_limits_multiply(ready.layout.grid.width)
    .within_limits_add(block.x);
  let Ok(at_2) = index(at);

  let blocks = match &mut image.store {
    Store::Gathering(gathered) => gathered.get_mut(slot),
    Store::Straight => None,
  };

  match blocks.and_then(|blocks_2| blocks_2.get_mut(at_2)) {
    Some(coefficients) => Ok(coefficients),
    None => Err(JpegError::Corrupt),
  }
}

fn sequential(
  walk: &mut Walk<'_>,
  tools: (Codes<'_>, &Prepared),
  component: u32,
  read: &mut Read,
) -> Result<(), JpegError> {
  let (codes, prepared) = tools;
  let kept = &prepared.kept;
  let Ok(slot) = index(component);
  let Ok(count) = index(kept.count);
  let Ok(done) = fitted::<_, u32>(read.marks.len());
  let Ok(from) = index(done.within_limits_multiply(kept.count));

  let values = read
    .values
    .get_mut(from..from.within_limits_add(count))
    .ok_or(JpegError::Corrupt)?;

  let mut bits = walk.bits;
  let category = codes.dc.decode(&mut bits)?;
  let Ok(difference) = bits.extended(u32::from(category));

  let average = match walk.predictions.get_mut(slot) {
    Some(prediction) => {
      *prediction = prediction.wrapping_add(difference);

      *prediction
    }
    None => return Err(JpegError::Corrupt),
  };

  match values.first_mut() {
    Some(first) => {
      let Ok(average_2) = fitted::<i32, i16>(average);

      *first = average_2;
    }
    None => return Err(JpegError::Corrupt),
  }

  let mut marks = 1u16;
  let mut zigzag = 1u32;

  for _symbol in 1..=LAST {
    match zigzag.cmp(&kept.reach) {
      Ordering::Greater => break,
      Ordering::Less | Ordering::Equal => {}
    }

    let Step { advance, value } = codes.ac.ac(&mut bits)?;
    let landed = zigzag.within_limits_add(advance).within_limits_subtract(1);

    zigzag = zigzag.within_limits_add(advance);

    match value {
      0 => {}
      _ => {
        let mark = retained_ac(kept, values, landed, value)?;

        marks |= mark;
      }
    }
  }

  read.marks.push(marks);

  walk.bits = bits;

  passed(walk, codes.ac, zigzag)
}

fn retained_ac(
  kept: &Retained,
  values: &mut [i16],
  landed: u32,
  value: i32,
) -> Result<u16, JpegError> {
  let Ok(at) = index(landed);

  match (kept.slots.get(at), kept.marks.get(at)) {
    (Some(&UNKEPT), _) => Ok(0),
    (Some(slot), Some(mark)) => {
      let Ok(place) = index(*slot);
      let Ok(coefficient) = fitted::<i32, i16>(value);
      let into = values.get_mut(place).ok_or(JpegError::Corrupt)?;

      *into = coefficient;

      Ok(*mark)
    }
    (_, _) => Err(JpegError::Corrupt),
  }
}

fn passed(walk: &mut Walk<'_>, ac: &Huffman, from: u32) -> Result<(), JpegError> {
  let mut bits = walk.bits;
  let mut zigzag = from;

  for _symbol in 0..=LAST {
    match zigzag.cmp(&LAST) {
      Ordering::Greater => break,
      Ordering::Less | Ordering::Equal => {}
    }

    let Step { advance, value } = ac.ac(&mut bits)?;

    zigzag = zigzag.within_limits_add(advance);

    passed_for_symbol(zigzag, value)?;
  }

  walk.bits = bits;

  Ok(())
}

fn passed_for_symbol(zigzag: u32, value: i32) -> Result<(), JpegError> {
  match (value, zigzag.within_limits_subtract(1).cmp(&LAST)) {
    (0, _) | (_, Ordering::Less | Ordering::Equal) => {}
    (_, Ordering::Greater) => return Err(JpegError::Corrupt),
  }

  Ok(())
}

fn dc_first(
  walk: &mut Walk<'_>,
  dc: &Huffman,
  coefficients: &mut [i16; 64],
  at: (u32, u32),
) -> Result<(), JpegError> {
  let (component, low) = at;
  let Ok(slot) = index(component);
  let category = dc.decode(&mut walk.bits)?;
  let Ok(difference) = walk.bits.extended(u32::from(category));

  let average = match walk.predictions.get_mut(slot) {
    Some(prediction) => {
      *prediction = prediction.wrapping_add(difference);

      *prediction
    }
    None => return Err(JpegError::Corrupt),
  };

  let Ok(average_2) = fitted::<i32, i16>(average.wrapping_shl(low));

  match coefficients.first_mut() {
    Some(first) => *first = average_2,
    None => return Err(JpegError::Corrupt),
  }

  Ok(())
}

fn dc_refine(walk: &mut Walk<'_>, coefficients: &mut [i16; 64], low: u32) -> Result<(), Never> {
  let Ok(bit) = walk.bits.take(1);

  match (bit, coefficients.first_mut()) {
    (1.., Some(first)) => *first |= 1i16.wrapping_shl(low),
    (_, Some(_) | None) => {}
  }

  Ok(())
}

fn ac_first(
  walk: &mut Walk<'_>,
  ac: &Huffman,
  coefficients: &mut [i16; 64],
  spectral: Spectral,
) -> Result<(), JpegError> {
  match walk.empty_bands {
    0 => {}
    _ => {
      walk.empty_bands = walk.empty_bands.within_limits_subtract(1);

      return Ok(());
    }
  }

  let mut zigzag = spectral.band.start;

  for _symbol in 0..=LAST {
    match zigzag.cmp(&spectral.band.end) {
      Ordering::Greater => break,
      Ordering::Less | Ordering::Equal => {}
    }

    let symbol = ac.decode(&mut walk.bits)?;
    let run = u32::from(symbol.wrapping_shr(4));
    let size = u32::from(symbol & 0x0F);

    match (run, size) {
      (ZERO_RUN, 0) => zigzag = zigzag.within_limits_add(16),
      (_, 0) => {
        let Ok(extra) = walk.bits.take(run);

        walk.empty_bands = 1u32
          .wrapping_shl(run)
          .within_limits_add(extra)
          .within_limits_subtract(1);

        break;
      }
      (_, _) => {
        zigzag = zigzag.within_limits_add(run);

        let Ok(value) = walk.bits.extended(size);
        let Ok(value_2) = fitted::<i32, i16>(value.wrapping_shl(spectral.low));
        let Ok(at) = index(zigzag);

        match coefficients.get_mut(at) {
          Some(coefficient) => *coefficient = value_2,
          None => return Err(JpegError::Corrupt),
        }

        zigzag = zigzag.within_limits_add(1);
      }
    }
  }

  Ok(())
}

fn ac_refine(
  walk: &mut Walk<'_>,
  ac: &Huffman,
  coefficients: &mut [i16; 64],
  spectral: Spectral,
) -> Result<(), JpegError> {
  let reached = match walk.empty_bands {
    0 => refined(walk, ac, coefficients, spectral)?,
    _ => spectral.band.start,
  };

  match walk.empty_bands {
    0 => {}
    _ => {
      let Ok(()) = corrected_after(walk, coefficients, (spectral, reached));

      walk.empty_bands = walk.empty_bands.within_limits_subtract(1);
    }
  }

  Ok(())
}

fn refined(
  walk: &mut Walk<'_>,
  ac: &Huffman,
  coefficients: &mut [i16; 64],
  spectral: Spectral,
) -> Result<u32, JpegError> {
  let positive = 1i32.wrapping_shl(spectral.low);
  let mut zigzag = spectral.band.start;

  for _symbol in 0..=LAST {
    match zigzag.cmp(&spectral.band.end) {
      Ordering::Greater => break,
      Ordering::Less | Ordering::Equal => {}
    }

    let symbol = ac.decode(&mut walk.bits)?;
    let run = u32::from(symbol.wrapping_shr(4));

    let fresh = match (run, symbol & 0x0F) {
      (ZERO_RUN, 0) => None,
      (_, 0) => {
        let Ok(extra) = walk.bits.take(run);

        walk.empty_bands = 1u32.wrapping_shl(run).within_limits_add(extra);

        break;
      }
      (_, _) => {
        let Ok(sign) = walk.bits.take(1);

        Some({
          let Ok(selected_sign) = refined_sign(positive, sign);
          selected_sign
        })
      }
    };

    let Ok(reached) = advanced(walk, coefficients, (spectral, zigzag, run));

    zigzag = reached;

    refined_for_symbol(coefficients, zigzag, fresh)?;

    zigzag = zigzag.within_limits_add(1);
  }

  Ok(zigzag)
}

fn refined_sign(positive: i32, sign: u32) -> Result<i32, Never> {
  Ok(match sign {
    0 => positive.wrapping_neg(),
    _ => positive,
  })
}

fn refined_for_symbol(
  coefficients: &mut [i16; 64],
  zigzag: u32,
  fresh: Option<i32>,
) -> Result<(), JpegError> {
  match fresh {
    Some(value) => {
      let Ok(at) = index(zigzag);
      let Ok(value_2) = fitted::<i32, i16>(value);

      match coefficients.get_mut(at) {
        Some(coefficient) => *coefficient = value_2,
        None => return Err(JpegError::Corrupt),
      }
    }
    None => {}
  }

  Ok(())
}

fn advanced(
  walk: &mut Walk<'_>,
  coefficients: &mut [i16; 64],
  from: (Spectral, u32, u32),
) -> Result<u32, Never> {
  let (spectral, mut zigzag, mut zeros) = from;
  let positive = 1i32.wrapping_shl(spectral.low);

  for _coefficient in 0..=LAST {
    match zigzag.cmp(&spectral.band.end) {
      Ordering::Greater => break,
      Ordering::Less | Ordering::Equal => {}
    }

    let Ok(at) = index(zigzag);

    match coefficients.get_mut(at) {
      Some(0) => match zeros {
        0 => break,
        _ => zeros = zeros.within_limits_subtract(1),
      },
      Some(coefficient) => {
        let Ok(()) = corrected(&mut walk.bits, coefficient, positive);
      }
      None => break,
    }

    zigzag = zigzag.within_limits_add(1);
  }

  Ok(zigzag)
}

fn corrected(bits: &mut Bits<'_>, coefficient: &mut i16, positive: i32) -> Result<(), Never> {
  let Ok(bit) = bits.take(1);
  let current = i32::from(*coefficient);

  match (bit, current & positive, current) {
    (0, _, _) | (_, 1.., _) | (_, i32::MIN..=-1, _) => {}
    (_, 0, 0..) => {
      let Ok(moved) = fitted::<i32, i16>(current.wrapping_add(positive));

      *coefficient = moved;
    }
    (_, 0, i32::MIN..=-1) => {
      let Ok(moved) = fitted::<i32, i16>(current.wrapping_sub(positive));

      *coefficient = moved;
    }
  }

  Ok(())
}

fn corrected_after(
  walk: &mut Walk<'_>,
  coefficients: &mut [i16; 64],
  from: (Spectral, u32),
) -> Result<(), Never> {
  let (spectral, reached) = from;
  let positive = 1i32.wrapping_shl(spectral.low);
  let Ok(start) = index(reached);
  let Ok(past) = index(spectral.band.end.within_limits_add(1));

  match coefficients.get_mut(start..past) {
    Some(rest) => {
      for coefficient in rest {
        match *coefficient {
          0 => {}
          _ => {
            let Ok(()) = corrected(&mut walk.bits, coefficient, positive);
          }
        }
      }
    }
    None => {}
  }

  Ok(())
}

pub(crate) fn finished(
  image: Image,
  tables: &Tables,
  colors: ColorSpace,
  spread: Spread<'_>,
) -> Result<(Size<u32>, Vec<u8>), JpegError> {
  let Image {
    frame,
    geometry,
    planes: held,
    store,
    painting,
  } = image;
  let mut image_2 = Image {
    frame,
    geometry,
    planes: held,
    store: Store::Straight,
    painting,
  };

  match store {
    Store::Straight => {}
    Store::Gathering(gathered) => {
      drawn_gathered(&mut image_2, &gathered, tables, colors, spread)?
    }
  }

  let Ok(()) = planes(&mut image_2, Holding::Whole);

  let ready: Vec<u32> = image_2
    .planes
    .iter()
    .zip(&image_2.geometry.layouts)
    .map(|(plane, layout)| {
      let Ok(size) = frame::plane(*layout);

      plane.top.within_limits_add(plane.rows).min(size.height)
    })
    .collect();

  assembly::painted(&mut image_2, &ready, colors, spread)?;

  let Ok(upright) = image_2
    .painting
    .orientation
    .upright(image_2.geometry.output);

  Ok((upright, image_2.painting.bytes))
}

fn drawn_gathered(
  image: &mut Image,
  gathered: &[Vec<[i16; 64]>],
  tables: &Tables,
  colors: ColorSpace,
  spread: Spread<'_>,
) -> Result<(), JpegError> {
  let drawings = drawn_gathered_drawings(image, tables)?;

  let Ok(()) = planes(image, Holding::Rolling);
  let units = image.geometry.units.height;
  let Ok(round) = index(ROUND);

  for first in (0..units).step_by(round.max(1)) {
    let last = first.within_limits_add(ROUND).min(units);
    let mut tasks = Vec::new();

    for ((drawing, plane), blocks) in drawings.iter().zip(image.planes.iter_mut()).zip(gathered) {
      strips::gathered(plane, blocks, drawing, (first, last), &mut tasks)?;
    }

    spread(&tasks)?;

    drop(tasks);

    painted_round(image, Some(colors), last, spread)?;
  }

  Ok(())
}

fn drawn_gathered_drawings(
  image: &mut Image,
  tables: &Tables,
) -> Result<Vec<Drawing>, JpegError> {
  let mut drawings = Vec::new();

  for ((at, component), layout) in (0u32..)
    .zip(&image.frame.components)
    .zip(&image.geometry.layouts)
  {
    let quantization = quantization(tables, component.quantization)?;
    let Ok(prepared) = kept::prepared(quantization, layout.drawn);
    let each = Size {
      width: 1,
      height: 1,
    };

    drawings.push(Drawing {
      component: at,
      layout: *layout,
      each,
      prepared,
    });
  }

  Ok(drawings)
}
