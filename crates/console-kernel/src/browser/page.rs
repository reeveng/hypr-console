//! The walkthrough's local text renderer. It paints into the lent frame and
//! clips to the visible viewport. The address arrives through a bounded channel.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use alloc::vec::Vec;
use console_core_computer_concepts::Equality;

use console_core_geometry::Size;
use console_core_uniform_resource_locators::DataUrl;
use console_core_web_engine::FrameLayout;
use console_kernel_handles::{ByteCount, HandleError};

use crate::screen::{DOTS, glyph};

const SCALE: u64 = 2;
const CELL: u64 = {
  let Ok(value) = WithinLimits(8_u64).multiply(SCALE);
  value
};
const MARGIN: u64 = CELL;
const PAPER: [u8; 4] = [255; 4];
const INK: [u8; 4] = [0, 0, 0, 255];

enum CharsetSupport {
  Supported,
  Unsupported,
}

impl From<bool> for CharsetSupport {
  fn from(supported: bool) -> Self {
    match supported {
      true => Self::Supported,
      false => Self::Unsupported,
    }
  }
}

enum Character {
  Control,
  Printable,
}

impl From<bool> for Character {
  fn from(control: bool) -> Self {
    match control {
      true => Self::Control,
      false => Self::Printable,
    }
  }
}

pub(super) fn frame_bytes(size: Size<u32>) -> Result<ByteCount, HandleError> {
  (!(size.width == 0 || size.height == 0))
    .then_some(())
    .ok_or(HandleError::BadState)?;

  FrameLayout::rgba(size)
    .map(|frame| ByteCount(frame.bytes))
    .map_err(|_invalid_layout| HandleError::NoResources)
}

pub(super) fn decode(address: &str) -> Result<Vec<u8>, HandleError> {
  let url = DataUrl::process(address).map_err(|_| HandleError::BadState)?;
  let Ok(mime) = url.mime_type();
  let Ok((media_type, subtype)) = mime.essence();
  let Ok(charset) = mime.get_parameter("charset");
  (media_type == "text" && subtype == "plain")
    .then_some(())
    .ok_or(HandleError::BadState)?;
  let (body, _fragment) = url.decode_to_vec().map_err(|_| HandleError::BadState)?;
  decode_charset(charset, body)
}

fn decode_charset(charset: Option<&str>, body: Vec<u8>) -> Result<Vec<u8>, HandleError> {
  match charset {
    None => Ok(body),
    Some(name) => decode_named(name, body),
  }
}

fn decode_named(name: &str, body: Vec<u8>) -> Result<Vec<u8>, HandleError> {
  match CharsetSupport::from(
    name.eq_ignore_ascii_case("utf-8")
      || (name.eq_ignore_ascii_case("us-ascii") && body.is_ascii()),
  ) {
    CharsetSupport::Supported => Ok(body),
    CharsetSupport::Unsupported => Err(HandleError::BadState),
  }
}

pub(super) fn paint(
  size: Size<u32>,
  text: &str,
  pixels: &mut [[u8; 4]],
) -> Result<(), HandleError> {
  let width = u64::from(size.width);
  let height = u64::from(size.height);
  check_dimensions(pixels, Size { width, height })?;

  pixels.fill(PAPER);
  let columns = width
    .within_limits_subtract(MARGIN.within_limits_multiply(2))
    .div_euclid(CELL);
  let rows = height
    .within_limits_subtract(MARGIN.within_limits_multiply(2))
    .div_euclid(CELL);

  match (columns, rows) {
    (0, _) | (_, 0) => return Ok(()),
    (_, _) => {}
  }

  paint_text(
    pixels,
    width,
    Size {
      width: columns,
      height: rows,
    },
    text,
  )
}

struct Cursor {
  column: u64,
  row: u64,
}

impl Cursor {
  fn position(
    &mut self,
    character: char,
    columns: u64,
  ) -> Result<Option<char>, console_core_never::Never> {
    match character {
      '\n' => {
        self.column = 0;
        self.row = self.row.within_limits_add(1);
        Ok(None)
      }
      '\r' => Ok(None),
      other => {
        match Equality::from(self.column == columns) {
          Equality::Equal => {
            self.column = 0;
            self.row = self.row.within_limits_add(1);
          }
          Equality::Unequal => {}
        }

        Ok(Some(other))
      }
    }
  }
}

fn paint_text(
  pixels: &mut [[u8; 4]],
  width: u64,
  grid: Size<u64>,
  text: &str,
) -> Result<(), HandleError> {
  let mut cursor = Cursor { column: 0, row: 0 };

  for character in text.chars() {
    let Ok(visible) = cursor.position(character, grid.width);

    match (visible, cursor.row.cmp(&grid.height)) {
      (_, core::cmp::Ordering::Greater | core::cmp::Ordering::Equal) => break,
      (None, core::cmp::Ordering::Less) => continue,
      (Some(letter), core::cmp::Ordering::Less) => {
        paint_character(pixels, width, &cursor, letter)?
      }
    }

    cursor.column = cursor.column.within_limits_add(1);
  }

  Ok(())
}

fn check_dimensions(
  pixels: &mut [[u8; 4]],
  Size { width, height }: Size<u64>,
) -> Result<(), HandleError> {
  let length = u64::try_from(pixels.len()).map_err(|_wide| HandleError::NoResources)?;
  (width.checked_mul(height) == Some(length))
    .then_some(())
    .ok_or(HandleError::BadState)?;
  Ok(())
}

fn paint_character(
  pixels: &mut [[u8; 4]],
  width: u64,
  cursor: &Cursor,
  character: char,
) -> Result<(), HandleError> {
  let left = MARGIN.within_limits_add(cursor.column.within_limits_multiply(CELL));
  let top = MARGIN.within_limits_add(cursor.row.within_limits_multiply(CELL));
  let visible = match character {
    '\t' => ' ',
    other => match Character::from(other.is_control()) {
      Character::Control => '\u{fffd}',
      Character::Printable => other,
    },
  };
  let Ok(scanlines) = glyph(visible);
  paint_glyph(pixels, width, Cell { left, top }, scanlines)?;
  Ok(())
}

struct Cell {
  left: u64,
  top: u64,
}

fn paint_glyph(
  pixels: &mut [[u8; 4]],
  width: u64,
  cell: Cell,
  scanlines: [u8; 8],
) -> Result<(), HandleError> {
  for (y, scanline) in (0_u64..).zip(scanlines) {
    for (x, _) in (0_u64..).zip(DOTS).reject(|(_, dot)| scanline & dot == 0) {
      let left = cell.left.within_limits_add(x.within_limits_multiply(SCALE));
      let top = cell.top.within_limits_add(y.within_limits_multiply(SCALE));

      for down in 0..SCALE {
        let start = top
          .within_limits_add(down)
          .within_limits_multiply(width)
          .within_limits_add(left);
        ink(pixels, start)?;
      }
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "the frame's fixed-width pixel offset is converted at the slice lookup"
  )
)]
fn ink(pixels: &mut [[u8; 4]], start: u64) -> Result<(), HandleError> {
  let first = usize::try_from(start).map_err(|_wide| HandleError::NoResources)?;
  let end = first.within_limits_add(2);
  let run = pixels.get_mut(first..end).ok_or(HandleError::BadState)?;
  run.fill(INK);

  Ok(())
}
