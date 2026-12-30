//! The lines the kernel says, drawn where somebody holding the machine can read them.
//!
//! The serial port is where a line goes under QEMU and on a desk with a cable.
//! A handheld has no such port, and a kernel that says everything there has,
//! on the one machine it is written for, booted without a word. The firmware
//! lends the other place: the graphics output protocol names a run of memory
//! that is the panel, and unlike every other thing in boot services that
//! memory is still the panel after they have gone.
//!
//! What is here is the arithmetic and none of the machine: a run of pixels
//! somebody lends, how the panel lays them out, and where the dots of a
//! character land in it. The test lends a vector, the firmware edge lends the
//! panel, and the same lines are drawn in both.
//!
//! The characters are `console-core-bitmap-font`'s, eight dots square and
//! taken whole from `font8x8` rather than drawn again. The text engine the
//! desktop shapes with wants a heap, a font file and floating point, and this
//! has to say a fault's line with none of the three.
//!
//! The Legion Go's panel is taller than it is wide and is mounted on its
//! side: Linux's table of such panels calls it left side up, meaning the
//! panel's own left edge is the top of what a person sees. So a panel that
//! reports itself taller than wide is drawn turned, which is a decision made
//! from the shape because there is no table here yet to make it from, and a
//! monitor stood on end will show its lines sideways until there is.
//!
//! Diagnostic text is monochrome. Graphical views use RGB colours and the
//! store translates them to the channel order reported by the firmware.
//! When the lines reach the bottom the page is turned rather than scrolled: a
//! scroll moves every pixel on the panel for each line, and what this draws is
//! a boot's worth of lines and then the one that says why it stopped. Both the
//! turn and the wrap at the right edge wait for the character that needs them,
//! so a line that exactly fills the panel is not followed by an empty one and
//! the last line on a page is still there to be read.
//!
//! The framebuffer constructor borrows an aligned, writable region the caller
//! keeps mapped and exclusively owned for the screen's lifetime.
//! Drawing clips upright picture coordinates before rotating into physical
//! rows, leaving scan-line padding untouched. The mirror keeps full-intensity
//! RGB even when the display needs dimming or a different channel order.
//! Presenting consumes the damage span. Reset clears the separate span painted
//! since the previous reset, initially the entire unknown surface.

use alloc::boxed::Box;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use core::cmp::Ordering;
use core::fmt;
use core::num::NonZero;
use core::ops::Range;
use core::ptr;

use console_core_bitmap_font::legacy::BASIC_LEGACY;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::checked_index;
use console_core_screen_orientation::Mounted;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};

pub const LIT: u32 = 0x00ff_ffff;

pub const DARK: u32 = 0;

const GLYPH: u64 = 8;

const PIXEL_BYTES: u64 = 4;

const COLUMNS_WANTED: u64 = 120;

pub const DOTS: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

const NOT_IN_THE_FONT: [u8; 8] = [0xff; 8];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pixels(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panel {
  pub width: Pixels,
  pub height: Pixels,
  pub scan_line: Pixels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
  Upright,
  LeftSideUp,
}

impl From<Mounted> for Orientation {
  fn from(mounted: Mounted) -> Self {
    match mounted {
      Mounted::Sideways => Self::LeftSideUp,
      Mounted::Upright => Self::Upright,
    }
  }
}

enum Placement {
  Frame,
  Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenError {
  TooSmall(Panel),
  ScanLineShorterThanWidth(Panel),
  LentTooFewPixels(Panel),
  InvalidFramebuffer,
  Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
  column: u64,
  row: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
  Presented,
  Skipped,
}

pub struct FramebufferRegion {
  pub base: u64,
  pub pixels: Pixels,
}

#[derive(Debug)]
pub struct Screen<'a> {
  pixels: PixelMemory<'a>,
  mirror: Option<Mirror>,
  damage: Range<u64>,
  painted: Range<u64>,
  display_shift: u32,
  pixel_count: u64,
  panel: Panel,
  orientation: Orientation,
  picture: Size<u64>,
  scale: u64,
  columns: u64,
  rows: u64,
  next: Cell,
  first_line: u64,
  page: Presentation,
  margin: u64,
  background: u32,
  channels: Channels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
  BlueFirst,
  RedFirst,
}

struct EncodedColour(u32);

#[derive(Debug)]
enum PixelMemory<'a> {
  Buffer(&'a mut [u32]),
  Framebuffer(u64),
}

impl Screen<'static> {
  #[doc = "# Safety"]
  #[doc = "Keep the entire framebuffer mapped, aligned, writable and exclusively available to this screen for its lifetime."]
  // SAFETY REVIEW: owner=screen granted the device mapping | bounds=checked base alignment and pixel extent | lifetime=caller retains mapping until screen drop | synchronization=caller excludes all other writers
  pub unsafe fn from_framebuffer(
    region: FramebufferRegion,
    panel: Panel,
  ) -> Result<Self, ScreenError> {
    let FramebufferRegion {
      base,
      pixels: Pixels(count),
    } = region;

    matches!((base, base.is_multiple_of(PIXEL_BYTES)), (1.., true))
      .then_some(())
      .ok_or(ScreenError::InvalidFramebuffer)?;

    let covered = count
      .checked_mul(PIXEL_BYTES)
      .and_then(|bytes| base.checked_add(bytes))
      .ok_or(ScreenError::Overflow)?;
    let _representable = checked_index(covered).map_err(|_wide| ScreenError::Overflow)?;

    Self::open(PixelMemory::Framebuffer(base), count, panel)
  }
}

impl Panel {
  #[must_use]
  pub fn orientation(&self) -> Result<Orientation, Never> {
    let Ok(size) = self.size();
    let Ok(mounted) = Mounted::of(size);
    Ok(Orientation::from(mounted))
  }

  fn size(&self) -> Result<Size<u64>, Never> {
    Ok(Size {
      width: self.width.0,
      height: self.height.0,
    })
  }

  fn pixels(&self) -> Result<u64, ScreenError> {
    self
      .scan_line
      .0
      .checked_mul(self.height.0)
      .ok_or(ScreenError::Overflow)
  }
}

impl<'a> Screen<'a> {
  pub fn new(pixels: &'a mut [u32], panel: Panel) -> Result<Self, ScreenError> {
    let Ok(count) = console_core_number_conversion::fixed_index(pixels.len());

    Self::open(PixelMemory::Buffer(pixels), count, panel)
  }

  fn open(pixels: PixelMemory<'a>, pixel_count: u64, panel: Panel) -> Result<Self, ScreenError> {
    let Ok(size) = panel.size();
    let Ok(mounted) = Mounted::of(size);
    let orientation = Orientation::from(mounted);
    let Ok(transform) = mounted.transform();
    let Ok(picture) = transform.picture_size(size);
    let (scale, columns, rows, needed) = text_grid(panel, picture)?;

    match (
      columns.min(rows) == 0,
      panel.scan_line.0 < panel.width.0,
      pixel_count < needed,
    ) {
      (true, _, _) => Err(ScreenError::TooSmall(panel)),
      (false, true, _) => Err(ScreenError::ScanLineShorterThanWidth(panel)),
      (false, false, true) => Err(ScreenError::LentTooFewPixels(panel)),
      (false, false, false) => {
        let mut screen = Screen {
          pixels,
          mirror: None,
          damage: 0..0,
          painted: 0..needed,
          display_shift: 0,
          pixel_count: needed,
          panel,
          orientation,
          picture,
          scale,
          columns,
          rows,
          next: Cell { column: 0, row: 0 },
          first_line: 0,
          page: Presentation::Skipped,
          margin: 0,
          background: DARK,
          channels: Channels::BlueFirst,
        };
        let Ok(()) = screen.clear();

        Ok(screen)
      }
    }
  }

  pub fn print(&mut self, line: &str) -> Result<(), Never> {
    for character in line.chars() {
      let Ok(()) = self.put(character);
    }

    self.new_line()
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    self.first_line = 0;
    self.page = Presentation::Skipped;
    self.margin = 0;
    self.background = DARK;
    self.next = Cell { column: 0, row: 0 };
    self.clear()
  }

  pub fn channels(&mut self, order: Channels) -> Result<(), Never> {
    self.channels = order;
    Ok(())
  }

  pub fn magnification(&self) -> Result<u64, Never> {
    let base = self
      .picture
      .width
      .div_euclid(GLYPH.within_limits_multiply(COLUMNS_WANTED))
      .max(1);
    Ok(self.scale.div_euclid(base))
  }

  pub fn picture_size(&self) -> Result<Size<u64>, Never> {
    Ok(self.picture)
  }

  #[doc = "Reserve the top of the picture for graphics until reset. Messages wrap in the remaining whole text rows."]
  pub fn messages_below(
    &mut self,
    origin: Point<u64>,
    background: u32,
  ) -> Result<Presentation, Never> {
    let cell = self.scale.within_limits_multiply(GLYPH);
    let first = origin.y.div_ceil(cell);
    let margin = origin.x.div_euclid(cell);

    match (first.cmp(&self.rows), margin.cmp(&self.columns)) {
      (Ordering::Less, Ordering::Less) => {}
      (Ordering::Equal | Ordering::Greater, _) | (_, Ordering::Equal | Ordering::Greater) => {
        return Ok(Presentation::Skipped);
      }
    }

    self.first_line = first;
    self.page = match first {
      0 => Presentation::Skipped,
      _ => Presentation::Presented,
    };
    self.margin = margin;
    self.background = background;
    self.next = Cell {
      column: margin,
      row: first,
    };
    let Ok(()) = self.rectangle(Point { x: 0, y: origin.y }, self.picture, background);
    Ok(Presentation::Presented)
  }

  pub fn graphics(&self) -> Result<Presentation, Never> {
    Ok(self.page)
  }

  #[doc = "A modal keeps the message area but hides the page's buttons and fields."]
  pub fn cover_page(&mut self) -> Result<(), Never> {
    self.page = Presentation::Skipped;
    Ok(())
  }

  fn clear_messages(&mut self) -> Result<Presentation, Never> {
    let y = self
      .first_line
      .within_limits_multiply(self.scale)
      .within_limits_multiply(GLYPH);
    let Ok(()) = self.rectangle(Point { x: 0, y }, self.picture, self.background);
    Ok(Presentation::Presented)
  }

  pub fn rectangle(&mut self, at: Point<u64>, size: Size<u64>, colour: u32) -> Result<(), Never> {
    let right = at.x.within_limits_add(size.width).min(self.picture.width);
    let bottom = at.y.within_limits_add(size.height).min(self.picture.height);

    match (at.x.cmp(&right), at.y.cmp(&bottom)) {
      (Ordering::Less, Ordering::Less) => {}
      (Ordering::Equal | Ordering::Greater, _) | (_, Ordering::Equal | Ordering::Greater) => {
        return Ok(());
      }
    }

    let (columns, rows) = match self.orientation {
      Orientation::Upright => (at.x..right, at.y..bottom),
      Orientation::LeftSideUp => {
        let height = self.panel.height.0;
        (
          at.y..bottom,
          height.within_limits_subtract(right)..height.within_limits_subtract(at.x),
        )
      }
    };
    let Ok(encoded) = self.physical_colour(colour);

    for row in rows {
      let start = row.within_limits_multiply(self.panel.scan_line.0);
      let range = start.within_limits_add(columns.start)..start.within_limits_add(columns.end);
      let Ok(()) = self.span(range, colour, EncodedColour(encoded));
    }

    Ok(())
  }

  pub fn letter(
    &mut self,
    at: Point<u64>,
    character: char,
    scale: u64,
    colour: u32,
  ) -> Result<(), Never> {
    let Ok(dots) = glyph(character);

    for (row, down) in dots.into_iter().zip(0_u64..) {
      'columns: for (mask, across) in DOTS.into_iter().zip(0_u64..) {
        match row & mask {
          0 => continue 'columns,
          _ => {}
        }

        let origin = Point {
          x: at.x.within_limits_add(across.within_limits_multiply(scale)),
          y: at.y.within_limits_add(down.within_limits_multiply(scale)),
        };
        let Ok(()) = self.rectangle(
          origin,
          Size {
            width: scale,
            height: scale,
          },
          colour,
        );
      }
    }

    Ok(())
  }

  pub fn draw_frame<const SIDE: usize>(
    &mut self,
    rows: &[[u32; SIDE]],
  ) -> Result<Presentation, Never> {
    let Ok(width) = console_core_number_conversion::fixed_index(SIDE);
    let Ok(height) = console_core_number_conversion::fixed_index(rows.len());

    self.draw_rows(
      Size { width, height },
      Placement::Frame,
      0,
      rows.iter().map(|row| row.iter().copied()),
    )
  }

  pub fn draw_monochrome_frame(
    &mut self,
    size: Size<u32>,
    pixels: &[[u8; 4]],
  ) -> Result<Presentation, Never> {
    let length = u64::from(size.width).within_limits_multiply(u64::from(size.height));

    let Ok(count) = console_core_number_conversion::fixed_index(pixels.len());

    match Equality::from(count == length) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(Presentation::Skipped),
    }

    self.visible_frame_rows(size, pixels)
  }

  fn visible_frame_rows(
    &mut self,
    size: Size<u32>,
    pixels: &[[u8; 4]],
  ) -> Result<Presentation, Never> {
    let lines = match checked_index(size.width).map(NonZero::new) {
      Ok(Some(width)) => pixels.chunks_exact(width.get()),
      Ok(None) => return Ok(Presentation::Skipped),
      Err(_wide) => return Ok(Presentation::Skipped),
    };
    let rows = lines.map(|row| {
      row
        .iter()
        .map(|[grey, _, _, _]| u32::from_le_bytes([*grey, *grey, *grey, 0]))
    });

    self.draw_rows(
      Size {
        width: u64::from(size.width),
        height: u64::from(size.height),
      },
      Placement::Frame,
      0,
      rows,
    )
  }

  pub fn draw_bitmap_rows<const WORDS: usize>(
    &mut self,
    bitmap: &[[u32; WORDS]],
    rows: Range<u64>,
  ) -> Result<Presentation, Never> {
    match rows.start.cmp(&rows.end) {
      core::cmp::Ordering::Less => {}
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        return Ok(Presentation::Skipped);
      }
    }

    let Ok(height) = console_core_number_conversion::fixed_index(bitmap.len());

    match rows.end.cmp(&height) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => {}
      core::cmp::Ordering::Greater => return Ok(Presentation::Skipped),
    }

    self.visible_bitmap_rows(bitmap, rows, height)
  }

  fn visible_bitmap_rows<const WORDS: usize>(
    &mut self,
    bitmap: &[[u32; WORDS]],
    rows: Range<u64>,
    height: u64,
  ) -> Result<Presentation, Never> {
    let first = rows.start;
    let Ok(native_rows) = console_core_number_conversion::indices(rows);

    let rows_to_draw = match bitmap.get(native_rows) {
      Some(visible_rows) => visible_rows,
      None => return Ok(Presentation::Skipped),
    };
    let Ok(words) = console_core_number_conversion::fixed_index(WORDS);

    let size = Size {
      width: words.within_limits_multiply(32),
      height,
    };
    self.draw_rows(
      size,
      Placement::Center,
      first,
      rows_to_draw.iter().map(|row| {
        row
          .iter()
          .flat_map(|word| word.to_le_bytes())
          .flat_map(|byte| {
            DOTS.map(|bit| match byte & bit {
              0 => LIT,
              _ => DARK,
            })
          })
      }),
    )
  }

  fn draw_rows(
    &mut self,
    size: Size<u64>,
    placement: Placement,
    first_row: u64,
    rows: impl IntoIterator<Item = impl IntoIterator<Item = u32>>,
  ) -> Result<Presentation, Never> {
    let Size {
      width: wide,
      height: tall,
    } = self.picture;
    let Size { width, height } = size;

    match (width, height, width.cmp(&wide), height.cmp(&tall)) {
      (0, _, _, _)
      | (_, 0, _, _)
      | (_, _, Ordering::Greater, _)
      | (_, _, _, Ordering::Greater) => {
        return Ok(Presentation::Skipped);
      }
      _fits => {}
    }

    let fit = wide.div_euclid(width).min(tall.div_euclid(height));
    let (size_divisor, margin_divisor) = match placement {
      Placement::Frame => (4, 1),
      Placement::Center => (2, 2),
    };
    let scale = fit.div_euclid(size_divisor).max(1);
    let left = wide
      .within_limits_subtract(width.within_limits_multiply(scale))
      .div_euclid(margin_divisor);
    let top = tall
      .within_limits_subtract(height.within_limits_multiply(scale))
      .div_euclid(margin_divisor);

    self.fill_cells(first_row, rows, (scale, left, top))
  }

  fn fill_cells(
    &mut self,
    first_row: u64,
    rows: impl IntoIterator<Item = impl IntoIterator<Item = u32>>,
    (scale, left, top): (u64, u64, u64),
  ) -> Result<Presentation, Never> {
    for (row, y) in rows.into_iter().zip(first_row..self.picture.height) {
      let mut origin = Point {
        x: left,
        y: top.within_limits_add(y.within_limits_multiply(scale)),
      };
      let mut run = None;
      let mut width = 0u64;

      for next in row
        .into_iter()
        .map(Some)
        .chain([None])
        .zip(0..=self.picture.width)
        .map(|(pixel, _)| pixel)
      {
        match (run, Equality::from(run == next)) {
          (Some(colour), Equality::Unequal) => {
            let Ok(()) = self.rectangle(
              origin,
              Size {
                width,
                height: scale,
              },
              colour,
            );
            origin.x = origin.x.within_limits_add(width);
            width = 0;
          }
          (None, _) | (Some(_), Equality::Equal) => {}
        }

        run = next;
        width = width.within_limits_add(scale);
      }
    }

    Ok(Presentation::Presented)
  }

  fn put(&mut self, character: char) -> Result<(), Never> {
    match character {
      '\n' => self.new_line(),
      '\r' => Ok(()),
      drawn => {
        let Ok(()) = self.draw(drawn);

        self.advance()
      }
    }
  }

  fn advance(&mut self) -> Result<(), Never> {
    self.next.column = self.next.column.within_limits_add(1);

    Ok(())
  }

  fn new_line(&mut self) -> Result<(), Never> {
    self.next = Cell {
      column: self.margin,
      row: self.next.row.within_limits_add(1),
    };

    Ok(())
  }

  #[doc = "Consume the span of physical pixel offsets touched since the last presentation, including stride."]
  pub fn take_damage(&mut self) -> Result<Range<u64>, Never> {
    Ok(core::mem::take(&mut self.damage))
  }

  fn touched(&mut self, range: Range<u64>, original: u32) -> Result<(), Never> {
    let extend = |span: &mut Range<u64>| match span.start.cmp(&span.end) {
      Ordering::Equal | Ordering::Greater => *span = range.clone(),
      Ordering::Less => {
        span.start = span.start.min(range.start);
        span.end = span.end.max(range.end);
      }
    };
    extend(&mut self.damage);

    match original {
      DARK => {}
      _ => extend(&mut self.painted),
    }

    Ok(())
  }

  fn clear(&mut self) -> Result<(), Never> {
    let painted = core::mem::take(&mut self.painted);
    self.span(painted, DARK, EncodedColour(DARK))
  }

  fn span(
    &mut self,
    range: Range<u64>,
    original: u32,
    EncodedColour(encoded): EncodedColour,
  ) -> Result<(), Never> {
    match (
      range.start.cmp(&range.end),
      range.end.cmp(&self.pixel_count),
    ) {
      (Ordering::Less, Ordering::Less | Ordering::Equal) => {}
      (Ordering::Equal | Ordering::Greater, _) | (_, Ordering::Greater) => return Ok(()),
    }

    let Ok(()) = self.touched(range.clone(), original);
    let Ok(()) = self.mirror_span(range.clone(), original);
    self.write_span(range, encoded)
  }

  fn mirror_span(&mut self, range: Range<u64>, original: u32) -> Result<(), Never> {
    let Ok(indices) = console_core_number_conversion::indices(range);

    match self
      .mirror
      .as_mut()
      .and_then(|mirror| mirror.live.get_mut(indices))
    {
      Some(row) => row.fill(original),
      None => {}
    }

    Ok(())
  }

  fn write_span(&mut self, range: Range<u64>, encoded: u32) -> Result<(), Never> {
    let Ok(indices) = console_core_number_conversion::indices(range.clone());

    match &mut self.pixels {
      PixelMemory::Buffer(pixels) => match pixels.get_mut(indices) {
        Some(row) => row.fill(encoded),
        None => {}
      },
      PixelMemory::Framebuffer(base) => {
        for pixel in range {
          let address = base.within_limits_add(pixel.within_limits_multiply(PIXEL_BYTES));
          let Ok(()) = paint_framebuffer(address, encoded);
        }
      }
    }

    Ok(())
  }

  fn write_pixel(&mut self, index: u64, colour: u32) -> Result<(), Never> {
    match ::core::cmp::PartialOrd::partial_cmp(&(index), &(self.pixel_count)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => return Ok(()),
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    let Ok(()) = self.touched(index..index.within_limits_add(1), colour);

    match &mut self.mirror {
      Some(mirror) => {
        let Ok(()) = paint_buffer(&mut mirror.live, index, colour);
      }
      None => {}
    }

    self.store_pixel(index, colour)
  }

  fn physical_colour(&self, original: u32) -> Result<u32, Never> {
    let mask = match self.display_shift {
      0 => u32::MAX,
      _ => 0x007f_7f7f,
    };
    let dimmed = original.wrapping_shr(self.display_shift) & mask;
    let colour = match self.channels {
      Channels::BlueFirst => dimmed,
      Channels::RedFirst => {
        let [blue, green, red, reserved] = dimmed.to_le_bytes();
        u32::from_le_bytes([red, green, blue, reserved])
      }
    };

    Ok(colour)
  }

  fn store_pixel(&mut self, index: u64, original: u32) -> Result<(), Never> {
    let Ok(colour) = self.physical_colour(original);

    match &mut self.pixels {
      PixelMemory::Buffer(pixels) => {
        let Ok(()) = paint_buffer(pixels, index, colour);
      }
      PixelMemory::Framebuffer(base) => {
        let at = base.within_limits_add(index.within_limits_multiply(PIXEL_BYTES));
        let Ok(()) = paint_framebuffer(at, colour);
      }
    }

    Ok(())
  }

  fn draw(&mut self, character: char) -> Result<(), Never> {
    let Ok(()) = match ::core::cmp::PartialOrd::partial_cmp(&(self.next.column), &(self.columns))
    {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => self.new_line(),
      Some(::core::cmp::Ordering::Less) | None => Ok(()),
    };

    match ::core::cmp::PartialOrd::partial_cmp(&(self.next.row), &(self.rows)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        let Ok(_) = self.clear_messages();
        self.next = Cell {
          column: self.margin,
          row: self.first_line,
        };
      }
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    self.draw_glyph(character)
  }

  fn draw_glyph(&mut self, character: char) -> Result<(), Never> {
    let Ok(glyph) = glyph(character);
    let cell = GLYPH.within_limits_multiply(self.scale);
    let left = self.next.column.within_limits_multiply(cell);
    let top = self.next.row.within_limits_multiply(cell);

    for (line, down) in glyph.iter().zip(0_u64..) {
      for (dot, across) in DOTS.iter().zip(0_u64..) {
        let colour = match line & dot {
          0 => self.background,
          _ => LIT,
        };

        let Ok(()) = self.fill(
          Point {
            x: left.within_limits_add(across.within_limits_multiply(self.scale)),
            y: top.within_limits_add(down.within_limits_multiply(self.scale)),
          },
          colour,
          self.scale,
        );
      }
    }

    Ok(())
  }

  fn fill(&mut self, origin: Point<u64>, colour: u32, scale: u64) -> Result<(), Never> {
    for down in 0..scale {
      for across in 0..scale {
        let Ok(()) = self.set(
          Point {
            x: origin.x.within_limits_add(across),
            y: origin.y.within_limits_add(down),
          },
          colour,
        );
      }
    }

    Ok(())
  }

  fn set(&mut self, at: Point<u64>, colour: u32) -> Result<(), Never> {
    let place = match self.orientation {
      Orientation::Upright => Some((at.x, at.y)),
      Orientation::LeftSideUp => self
        .panel
        .height
        .0
        .checked_sub(1)
        .and_then(|last| last.checked_sub(at.x))
        .map(|from_the_top| (at.y, from_the_top)),
    };
    let index = place.and_then(|(x, y)| {
      y.checked_mul(self.panel.scan_line.0)
        .and_then(|before| before.checked_add(x))
    });

    match index {
      Some(offset) => self.write_pixel(offset, colour),
      None => Ok(()),
    }
  }
}

fn text_grid(panel: Panel, picture: Size<u64>) -> Result<(u64, u64, u64, u64), ScreenError> {
  let Size {
    width: across,
    height: down,
  } = picture;
  let (scale, cell) = cell_size(across)?;
  let columns = across.div_euclid(cell);
  let rows = down.div_euclid(cell);
  let needed = panel.pixels()?;
  Ok((scale, columns, rows, needed))
}

fn cell_size(across: u64) -> Result<(u64, u64), ScreenError> {
  let wanted = GLYPH
    .checked_mul(COLUMNS_WANTED)
    .ok_or(ScreenError::Overflow)?;
  let scale = across.div_euclid(wanted).max(1);
  let cell = GLYPH.checked_mul(scale).ok_or(ScreenError::Overflow)?;
  Ok((scale, cell))
}

#[cfg_attr(
  dylint_lib = "explicit063_fault_has_recovery",
  expect(
    explicit063_fault_has_recovery,
    reason = "an index too wide for this machine cannot address the lent slice and is clipped"
  )
)]
fn paint_buffer(pixels: &mut [u32], index: u64, colour: u32) -> Result<(), Never> {
  match checked_index(index) {
    Ok(at) => match pixels.get_mut(at) {
      Some(pixel) => *pixel = colour,
      None => {}
    },
    Err(_wide) => {}
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "this is the only volatile store into the checked UEFI framebuffer region"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit063_fault_has_recovery",
  expect(
    explicit063_fault_has_recovery,
    reason = "the checked framebuffer range already fits pointer width; an out-of-range address is never dereferenced"
  )
)]
fn paint_framebuffer(address: u64, colour: u32) -> Result<(), Never> {
  match checked_index(address) {
    Ok(at) => {
      // SAFETY: the constructor checked range and alignment, and the pixel and span writers only supply an in-range address in the exclusively held region.
      // SAFETY REVIEW: owner=screen framebuffer | bounds=one aligned u32 in the validated pixel span | lifetime=mapping retained by screen owner | synchronization=exclusive drawing access and volatile device store
      unsafe { ptr::with_exposed_provenance_mut::<u32>(at).write_volatile(colour) };
    }
    Err(_wide) => {}
  }

  Ok(())
}

#[must_use]
pub fn glyph(character: char) -> Result<[u8; 8], Never> {
  let found = match u8::try_from(character) {
    Ok(code) => {
      let Ok(slot) = console_core_number_conversion::index(code);
      BASIC_LEGACY.get(slot)
    }
    Err(_past_one_byte) => None,
  };

  Ok(match found {
    Some(dots) => *dots,
    None => NOT_IN_THE_FONT,
  })
}

impl fmt::Write for Screen<'_> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    for character in text.chars() {
      let Ok(()) = self.put(character);
    }

    Ok(())
  }
}

impl fmt::Display for ScreenError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ScreenError::TooSmall(panel) => write!(
        to,
        "a panel {} by {} has no room for one character",
        panel.width.0, panel.height.0
      ),
      ScreenError::ScanLineShorterThanWidth(panel) => write!(
        to,
        "the panel says a line of it is {} pixels and is stored in {}",
        panel.width.0, panel.scan_line.0
      ),
      ScreenError::LentTooFewPixels(panel) => write!(
        to,
        "a panel {} by {} was lent fewer pixels than it has",
        panel.width.0, panel.height.0
      ),
      ScreenError::InvalidFramebuffer => {
        to.write_str("the framebuffer address is missing or unaligned")
      }
      ScreenError::Overflow => {
        to.write_str("the panel's size does not fit in the numbers it is counted in")
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use alloc::string::String;
  use alloc::vec::Vec;

  use super::*;

  fn drawn(pixels: &[u32], panel: Panel) -> Result<Vec<String>, ScreenError> {
    let stride = checked_index(panel.scan_line.0).map_err(|_too_wide| ScreenError::Overflow)?;
    let lines = match NonZero::new(stride) {
      Some(width) => pixels.chunks_exact(width.get()),
      None => return Err(ScreenError::InvalidFramebuffer),
    };

    Ok(
      lines
        .map(|line| {
          line
            .iter()
            .map(
              |pixel| match console_core_computer_concepts::Equality::from(*pixel == DARK) {
                console_core_computer_concepts::Equality::Equal => '.',
                console_core_computer_concepts::Equality::Unequal => '#',
              },
            )
            .collect()
        })
        .collect(),
    )
  }

  fn panel(size: Size<u64>) -> Result<Panel, Never> {
    Ok(Panel {
      width: Pixels(size.width),
      height: Pixels(size.height),
      scan_line: Pixels(size.width),
    })
  }

  #[test]
  fn headings_check_the_entire_band_before_drawing() -> Result<(), ScreenError> {
    let Ok(display) = panel(Size {
      width: 512,
      height: 64,
    });
    let mut pixels = [DARK; 32768];
    let mut screen = Screen::new(&mut pixels, display)?;
    let labels = [0, 15, 31, 48].map(|x| {
      (
        "A",
        Rectangle {
          origin: Point { x, y: 1 },
          size: Size {
            width: 15,
            height: 2,
          },
        },
      )
    });
    let mut invalid = labels;
    let last = invalid.last_mut().ok_or(ScreenError::Overflow)?;
    last.1.origin.x = 63;
    let Ok(()) = screen.headings(invalid);
    assert_eq!(screen.next, Cell { column: 0, row: 0 });

    for pixel in &pixels {
      assert_eq!(*pixel, DARK);
    }

    let mut valid = Screen::new(&mut pixels, display)?;
    let Ok(()) = valid.headings(labels);
    assert_eq!(valid.next, Cell { column: 0, row: 3 });
    assert!(pixels.contains(&LIT));
    Ok(())
  }

  #[test]
  fn frames_need_complete_rows_that_fit_the_picture() -> Result<(), ScreenError> {
    let Ok(display) = panel(Size {
      width: 8,
      height: 8,
    });
    let mut pixels = [DARK; 64];
    let mut screen = Screen::new(&mut pixels, display)?;
    assert_eq!(screen.draw_frame::<2>(&[]), Ok(Presentation::Skipped));
    assert_eq!(screen.draw_frame(&[[]]), Ok(Presentation::Skipped));
    assert_eq!(screen.draw_frame(&[[LIT; 9]]), Ok(Presentation::Skipped));
    let pair = Size {
      width: 2,
      height: 1,
    };
    assert_eq!(
      screen.draw_monochrome_frame(pair, &[[255; 4]]),
      Ok(Presentation::Skipped)
    );
    assert_eq!(
      screen.draw_frame(&[[LIT, LIT]]),
      Ok(Presentation::Presented)
    );
    assert_eq!(pixels.get(62..), Some([LIT, LIT].as_slice()));
    Ok(())
  }

  #[test]
  fn colour_rectangles_clip_before_rotating_and_skip_stride_padding() -> Result<(), ScreenError> {
    let panel = Panel {
      width: Pixels(8),
      height: Pixels(16),
      scan_line: Pixels(10),
    };

    for (order, expected) in [
      (Channels::BlueFirst, 0x123456),
      (Channels::RedFirst, 0x563412),
    ] {
      let mut pixels = [0; 160];
      let mut screen = Screen::new(&mut pixels, panel)?;
      let Ok(()) = screen.channels(order);
      let Ok(()) = screen.rectangle(
        Point { x: 14, y: 7 },
        Size {
          width: u64::MAX,
          height: 8,
        },
        0x123456,
      );
      assert_eq!(pixels.get(7), Some(&expected));
      assert_eq!(pixels.get(17), Some(&expected));
      assert_eq!(
        pixels
          .iter()
          .flat_map(|pixel| match *pixel {
            DARK => None,
            _ => Some(pixel),
          })
          .count(),
        2
      );
    }

    Ok(())
  }

  #[test]
  fn wrapping_messages_preserves_the_picture_until_reset() -> Result<(), ScreenError> {
    let Ok(display) = panel(Size {
      width: 32,
      height: 24,
    });
    let mut pixels = [0; 768];
    let mut screen = Screen::new(&mut pixels, display)?;
    let Ok(()) = screen.rectangle(
      Point { x: 0, y: 0 },
      Size {
        width: 32,
        height: 16,
      },
      0x123456,
    );
    assert_eq!(
      screen.messages_below(Point { x: 8, y: 16 }, 0x987654),
      Ok(Presentation::Presented)
    );
    let Ok(()) = screen.print("abc\ndef\nghi");
    assert_eq!(screen.graphics(), Ok(Presentation::Presented));
    let Ok(()) = screen.cover_page();
    assert_eq!(screen.graphics(), Ok(Presentation::Skipped));
    assert_eq!(screen.first_line, 2);
    assert_eq!(pixels.get(..512), Some([0x123456; 512].as_slice()));
    assert_eq!(pixels.get(512..520), Some([0x987654; 8].as_slice()));
    let mut fresh = Screen::new(&mut pixels, display)?;
    let Ok(_) = fresh.messages_below(Point { x: 8, y: 16 }, 0x987654);
    let Ok(()) = fresh.reset();
    assert_eq!(fresh.graphics(), Ok(Presentation::Skipped));
    assert_eq!(pixels, [DARK; 768]);
    Ok(())
  }

  #[test]
  fn bitmap_strips_keep_their_position_on_either_panel_orientation() -> Result<(), ScreenError> {
    let bitmap = [[0xaaaa_aaaa], [0x5555_5555], [0]];

    for size in [
      Size {
        width: 96,
        height: 48,
      },
      Size {
        width: 48,
        height: 96,
      },
    ] {
      let Ok(panel) = panel(size);
      let mut whole = [DARK; 4608];
      let mut strips = [DARK; 4608];
      let mut one = Screen::new(&mut whole, panel)?;
      let mut split = Screen::new(&mut strips, panel)?;
      assert_eq!(
        one.draw_bitmap_rows(&bitmap, 0..3),
        Ok(Presentation::Presented)
      );
      assert_eq!(
        split.draw_bitmap_rows(&bitmap, 1..3),
        Ok(Presentation::Presented)
      );
      assert_eq!(
        split.draw_bitmap_rows(&bitmap, 0..1),
        Ok(Presentation::Presented)
      );
      assert_eq!(whole, strips);
    }

    Ok(())
  }

  #[test]
  fn a_letter_is_drawn_in_the_dots_the_font_gives_it() -> Result<(), ScreenError> {
    let Ok(panel) = panel(Size {
      width: 8,
      height: 8,
    });
    let mut pixels = [LIT; 64];
    let mut screen = Screen::new(&mut pixels, panel)?;
    let Ok(()) = screen.print("A");

    let rendered = drawn(&pixels, panel)?;
    assert_eq!(
      rendered,
      [
        "..##....", ".####...", "##..##..", "##..##..", "######..", "##..##..", "##..##..",
        "........"
      ]
    );

    Ok(())
  }

  #[test]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the test lends its exclusive live and aligned local pixel array as the mapped framebuffer"
    )
  )]
  fn the_framebuffer_writes_pixels_at_the_firmware_stride() -> Result<(), ScreenError> {
    let panel = Panel {
      width: Pixels(8),
      height: Pixels(8),
      scan_line: Pixels(10),
    };
    let mut pixels = [LIT; 81];
    let base = u64::try_from(pixels.as_mut_ptr().expose_provenance())
      .map_err(|_wide| ScreenError::Overflow)?;
    // SAFETY: this array owns the aligned range and stays alive until the
    // screen is finished. The screen has sole access while it draws.
    // SAFETY REVIEW: owner=test framebuffer | bounds=81 aligned u32 cells including stride padding | lifetime=array outlives screen | synchronization=test reads only after drawing ends
    let mut screen = unsafe {
      Screen::from_framebuffer(
        FramebufferRegion {
          base,
          pixels: Pixels(81),
        },
        panel,
      )
    }?;
    let Ok(()) = screen.print("A");

    assert_eq!(
      pixels.get(10..20),
      Some([DARK, LIT, LIT, LIT, LIT, DARK, DARK, DARK, DARK, DARK].as_slice())
    );
    assert_eq!(pixels.last(), Some(&LIT));

    Ok(())
  }

  #[test]
  fn the_second_letter_is_beside_the_first_and_the_second_line_under_it()
  -> Result<(), ScreenError> {
    let Ok(panel) = panel(Size {
      width: 16,
      height: 16,
    });
    let mut pixels = [DARK; 256];
    let mut screen = Screen::new(&mut pixels, panel)?;
    let Ok(()) = screen.print("AA");
    let Ok(()) = screen.print("A");
    let lines = drawn(&pixels, panel)?;

    assert_eq!(lines.first().map(String::as_str), Some("..##......##...."));
    assert_eq!(lines.get(8).map(String::as_str), Some("..##............"));

    Ok(())
  }

  #[test]
  fn a_panel_taller_than_wide_is_drawn_with_its_left_side_up() -> Result<(), ScreenError> {
    let Ok(panel) = panel(Size {
      width: 8,
      height: 16,
    });
    let mut pixels = [DARK; 128];
    let mut screen = Screen::new(&mut pixels, panel)?;
    let Ok(()) = screen.print("A");

    let rendered = drawn(&pixels, panel)?;
    assert_eq!(
      rendered,
      [
        "........", "........", "........", "........", "........", "........", "........",
        "........", "........", "........", "..#####.", ".######.", "##..#...", "##..#...",
        ".######.", "..#####.",
      ]
    );

    Ok(())
  }

  #[test]
  fn a_wide_panel_draws_every_dot_as_a_square_of_pixels() -> Result<(), ScreenError> {
    let Ok(panel) = panel(Size {
      width: 1920,
      height: 16,
    });
    let mut pixels = [DARK; 30720];
    let mut screen = Screen::new(&mut pixels, panel)?;
    let Ok(()) = screen.print("A");
    let lines = drawn(&pixels, panel)?;

    assert_eq!(
      lines.first().and_then(|line| line.get(..16)),
      Some("....####........")
    );
    assert_eq!(
      lines.get(1).and_then(|line| line.get(..16)),
      Some("....####........")
    );
    assert_eq!(
      lines.get(2).and_then(|line| line.get(..16)),
      Some("..########......")
    );

    Ok(())
  }

  #[test]
  fn a_line_past_the_last_row_turns_the_page() -> Result<(), ScreenError> {
    let Ok(panel) = panel(Size {
      width: 8,
      height: 8,
    });
    let mut turned = [DARK; 64];
    let mut screen = Screen::new(&mut turned, panel)?;
    let Ok(()) = screen.print("A");
    let Ok(()) = screen.print("B");
    let mut fresh = [DARK; 64];
    let mut screen_2 = Screen::new(&mut fresh, panel)?;
    let Ok(()) = screen_2.print("B");

    assert_eq!(turned, fresh);
    let rendered = drawn(&turned, panel)?;
    assert_ne!(rendered.first().map(String::as_str), Some("..##...."));

    Ok(())
  }

  #[test]
  fn a_character_the_font_does_not_hold_is_a_block_rather_than_a_gap() -> Result<(), ScreenError>
  {
    let Ok(panel) = panel(Size {
      width: 8,
      height: 8,
    });
    let mut pixels = [DARK; 64];
    let mut screen = Screen::new(&mut pixels, panel)?;
    let Ok(()) = screen.print("\u{4e16}");

    assert_eq!(pixels, [LIT; 64]);

    Ok(())
  }

  #[test]
  fn snapshot_transitions_keep_the_saved_copy_until_forgotten() -> Result<(), Never> {
    use Snapshot::{Empty, Saved};

    for (before, request, state, effect) in [
      (Empty, Capture::Show, Empty, None),
      (Saved, Capture::Show, Saved, Some(CopyPixels::Restore)),
      (Empty, Capture::Save, Saved, Some(CopyPixels::Save)),
      (Saved, Capture::Save, Saved, Some(CopyPixels::Save)),
      (Empty, Capture::Forget, Empty, Some(CopyPixels::Erase)),
      (Saved, Capture::Forget, Empty, Some(CopyPixels::Erase)),
    ] {
      assert_eq!(
        Snapshot::handle(before, request),
        Ok(SingleTransition { state, effect })
      );
    }

    assert_eq!(
      Snapshot::initialize(&(), Some(Saved)),
      Ok(SingleTransition {
        state: Empty,
        effect: None
      })
    );
    Ok(())
  }

  #[test]
  fn reset_covers_all_prior_draws_across_publications_then_becomes_idle()
  -> Result<(), ScreenError> {
    let mut buffer = [LIT; 320];

    {
      let mut screen = Screen::new(
        &mut buffer,
        Panel {
          width: Pixels(16),
          height: Pixels(16),
          scan_line: Pixels(20),
        },
      )?;
      assert_eq!(screen.take_damage(), Ok(0..320));
      let Ok(()) = screen.write_pixel(26, LIT);
      assert_eq!(screen.take_damage(), Ok(26..27));
      let Ok(()) = screen.write_pixel(181, LIT);
      assert_eq!(screen.take_damage(), Ok(181..182));
      let Ok(()) = screen.reset();
      assert_eq!(screen.take_damage(), Ok(26..182));
      let Ok(()) = screen.reset();
      assert_eq!(screen.take_damage(), Ok(0..0));
    }

    assert_eq!(buffer, [DARK; 320]);
    Ok(())
  }

  #[test]
  fn damage_is_bounded_by_physical_writes_and_consumed_once() -> Result<(), ScreenError> {
    let mut pixels = [0; 320];
    let mut screen = Screen::new(
      &mut pixels,
      Panel {
        width: Pixels(16),
        height: Pixels(16),
        scan_line: Pixels(20),
      },
    )?;
    assert_eq!(screen.take_damage(), Ok(0..320));
    let Ok(()) = screen.rectangle(
      Point { x: 4, y: 3 },
      Size {
        width: 2,
        height: 2,
      },
      7,
    );
    let Ok(()) = screen.write_pixel(60, 9);
    assert_eq!(screen.take_damage(), Ok(60..86));
    assert_eq!(screen.take_damage(), Ok(0..0));
    Ok(())
  }

  #[test]
  fn a_panel_lent_fewer_pixels_than_it_has_is_refused() -> Result<(), Never> {
    let Ok(panel) = panel(Size {
      width: 8,
      height: 8,
    });
    let mut pixels = [DARK; 63];

    assert_eq!(
      Screen::new(&mut pixels, panel).map(|_screen| ()),
      Err(ScreenError::LentTooFewPixels(panel))
    );

    Ok(())
  }
}

#[doc = "The device mapping may be write-only. Only pixels drawn through this screen can become part of a snapshot."]
#[derive(Debug)]
struct Mirror {
  live: Box<[u32]>,
  saved: Box<[u32]>,
  snapshot: Snapshot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Snapshot {
  Empty,
  Saved,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capture {
  Save,
  Show,
  Forget,
}

#[derive(Debug, PartialEq, Eq)]
enum CopyPixels {
  Save,
  Restore,
  Erase,
}

impl EffectDependencies for CopyPixels {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Save | Self::Erase => &[Service::Memory],
      Self::Restore => &[Service::Memory, Service::Display],
    })
  }
}

#[doc = "Owner = The display owner provisions one live and one saved surface."]
#[doc = "Lifetime = 1 saved image until overwrite, forget or surface replacement"]
#[doc = "Cost = 1 copy or erase bounded by the provisioned surface size"]
#[doc = "Failure = Show skips an empty snapshot and missing surfaces disable capture."]
#[doc = "Recovery = Save replaces the snapshot and Forget erases the saved surface."]
#[doc = "Late events = Synchronous copies finish before the next request and initialization discards previous validity."]
#[doc = "Authorize Initialize by display owner -> none"]
#[doc = "Authorize Save by display owner -> Save"]
#[doc = "Authorize Show by display owner -> Restore"]
#[doc = "Authorize Forget by display owner -> Erase"]
impl SingleEffectMachine for Snapshot {
  type Input = ();
  type State = Self;
  type Request = Capture;
  type Effect = CopyPixels;

  #[doc = "Freshly provisioned surfaces never contain a saved image."]
  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, CopyPixels>, Never> {
    Ok(SingleTransition {
      state: Self::Empty,
      effect: None,
    })
  }

  fn handle(
    previous: Self,
    request: Capture,
  ) -> Result<SingleTransition<Self, CopyPixels>, Never> {
    let (state, effect) = match (previous, request) {
      (_, Capture::Save) => (Self::Saved, Some(CopyPixels::Save)),
      (_, Capture::Forget) => (Self::Empty, Some(CopyPixels::Erase)),
      (Self::Saved, Capture::Show) => (Self::Saved, Some(CopyPixels::Restore)),
      (Self::Empty, Capture::Show) => (Self::Empty, None),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Screen<'_> {
  #[doc = "Include scan-line padding so the host can reserve both surfaces before locking for installation."]
  pub fn capture_pixels(&self) -> Result<Pixels, Never> {
    Ok(Pixels(self.pixel_count))
  }

  #[doc = "The host supplies both fixed-size surfaces at startup. Drawing, saving and restoring require no allocation."]
  pub fn prepare_capture(
    &mut self,
    provision: impl FnMut(u64) -> Result<Option<Box<[u32]>>, Never>,
  ) -> Result<Presentation, Never> {
    let Ok(storage) = Mirror::prepare(self.pixel_count, provision);
    self.mirror = storage;
    let Ok(()) = self.reset();

    Ok(match &self.mirror {
      None => Presentation::Skipped,
      Some(_storage) => Presentation::Presented,
    })
  }

  pub fn capture(&mut self, action: Capture) -> Result<Presentation, Never> {
    let mut mirror = match self.mirror.take() {
      Some(mirror) => mirror,
      None => return Ok(Presentation::Skipped),
    };
    let Ok(result) = mirror.apply(action, self);
    self.mirror = Some(mirror);
    Ok(result)
  }
}

impl Mirror {
  fn prepare(
    count: u64,
    mut provision: impl FnMut(u64) -> Result<Option<Box<[u32]>>, Never>,
  ) -> Result<Option<Self>, Never> {
    let Ok(first) = provision(count);
    let mut live = match first {
      Some(pixels) => pixels,
      None => return Ok(None),
    };
    let Ok(second) = provision(count);
    let mut saved = match second {
      Some(pixels) => pixels,
      None => return Ok(None),
    };
    let Ok(live_length) = console_core_number_conversion::fixed_index(live.len());
    let Ok(saved_length) = console_core_number_conversion::fixed_index(saved.len());

    match Equality::from((live_length, saved_length) == (count, count)) {
      Equality::Equal => {}
      Equality::Unequal => return Ok(None),
    }

    live.fill(DARK);
    saved.fill(DARK);
    let Ok(start) = Snapshot::initialize(&(), None);
    Ok(Some(Self {
      live,
      saved,
      snapshot: start.state,
    }))
  }

  fn apply(&mut self, action: Capture, screen: &mut Screen<'_>) -> Result<Presentation, Never> {
    let Ok(work) = self.snapshot.observe(action);

    match work {
      None => return Ok(Presentation::Skipped),
      Some(CopyPixels::Erase) => self.saved.fill(DARK),
      Some(CopyPixels::Save) => {
        for (saved, live) in self.saved.iter_mut().zip(&self.live) {
          *saved = *live;
        }
      }
      Some(CopyPixels::Restore) => {
        let Ok(()) = self.restore(screen);
      }
    }

    Ok(Presentation::Presented)
  }

  fn restore(&mut self, screen: &mut Screen<'_>) -> Result<(), Never> {
    for (position, (live, saved)) in (0_u64..).zip(self.live.iter_mut().zip(&self.saved)) {
      *live = *saved;
      let Ok(()) = screen.write_pixel(position, *saved);
    }

    Ok(())
  }
}

impl Screen<'_> {
  pub fn panel_size(&self) -> Result<Size<u64>, Never> {
    self.panel.size()
  }

  pub fn text_size(&self) -> Result<Size<u64>, Never> {
    Ok(Size {
      width: self.columns,
      height: self.rows,
    })
  }

  #[doc = "Center each heading in its supplied text cells and leave the cursor below the band."]
  pub fn headings(&mut self, labels: [(&str, Rectangle<u64>); 4]) -> Result<(), Never> {
    let mut below = 0;

    for (label, area) in labels {
      let Ok(end) = area.end();
      let Ok(length) = console_core_number_conversion::fixed_index(label.len());

      match (area.size.width, area.size.height) {
        (12.., 2..)
          if end.x <= self.columns && end.y < self.rows && length <= area.size.width =>
        {
          below = below.max(end.y);
        }
        _ => return Ok(()),
      }
    }

    for (label, area) in labels {
      let Ok(length) = console_core_number_conversion::fixed_index(label.len());
      let offset = area.size.width.within_limits_subtract(length).div_euclid(2);
      self.next = Cell {
        column: area.origin.x.within_limits_add(offset),
        row: area
          .origin
          .y
          .within_limits_add(area.size.height.div_euclid(2)),
      };
      let Ok(()) = self.print(label);
    }

    self.next = Cell {
      column: 0,
      row: below,
    };
    Ok(())
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Appearance([u8; 2]);

impl Appearance {
  pub const DEFAULT: Self = Self([1, 100]);
}

impl TryFrom<[u8; 2]> for Appearance {
  type Error = ScreenError;

  fn try_from(bytes: [u8; 2]) -> Result<Self, Self::Error> {
    match bytes {
      [1 | 2, 50 | 100] => Ok(Self(bytes)),
      _ => Err(ScreenError::Overflow),
    }
  }
}

impl From<Appearance> for [u8; 2] {
  fn from(value: Appearance) -> Self {
    value.0
  }
}

impl Screen<'_> {
  #[doc = "Keep the mirror at original intensity so a saved frame is attenuated exactly once."]
  pub fn appearance(
    &mut self,
    Appearance([magnification, intensity]): Appearance,
  ) -> Result<(), ScreenError> {
    let (base, _) = cell_size(self.picture.width)?;
    let scale = base.within_limits_multiply(u64::from(magnification));
    let cell = GLYPH.within_limits_multiply(scale);
    let columns = self.picture.width.div_euclid(cell);
    let rows = self.picture.height.div_euclid(cell);

    matches!((columns, rows), (12.., 4..))
      .then_some(())
      .ok_or(ScreenError::TooSmall(self.panel))?;
    self.display_shift = u32::from(intensity == 50);
    self.scale = scale;
    self.columns = columns;
    self.rows = rows;
    let Ok(()) = self.reset();
    Ok(())
  }
}

impl Screen<'_> {
  #[doc = "Center the keys in the input surface's eight columns and four rows."]
  #[doc = "Leave the top row for typing feedback."]
  pub fn keypad(&mut self, labels: [[&str; 8]; 4]) -> Result<(), Never> {
    for (row, keys) in [1, 3, 5, 7].into_iter().zip(labels) {
      for (column, label) in [1, 3, 5, 7, 9, 11, 13, 15].into_iter().zip(keys) {
        let Ok(length) = console_core_number_conversion::fixed_index(label.len());
        self.next = Cell {
          row: self.rows.within_limits_multiply(row).div_euclid(8),
          column: self
            .columns
            .within_limits_multiply(column)
            .div_euclid(16)
            .within_limits_subtract(length.div_euclid(2)),
        };
        let Ok(()) = self.print(label);
      }
    }

    self.next = Cell { row: 0, column: 0 };
    Ok(())
  }
}
