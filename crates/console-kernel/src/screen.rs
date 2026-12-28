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
//! A dot is lit or dark and nothing else, because the firmware offers two
//! orders for the colours in a pixel and white is the same number in both.
//! When the lines reach the bottom the page is turned rather than scrolled: a
//! scroll moves every pixel on the panel for each line, and what this draws is
//! a boot's worth of lines and then the one that says why it stopped. Both the
//! turn and the wrap at the right edge wait for the character that needs them,
//! so a line that exactly fills the panel is not followed by an empty one and
//! the last line on a page is still there to be read.
//!
//! The framebuffer constructor borrows an aligned, writable region the caller
//! keeps mapped and exclusively owned for the screen's lifetime.

use alloc::boxed::Box;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use core::cmp::Ordering;
use core::fmt;
use core::num::NonZero;
use core::ops::Range;
use core::ptr;

use console_core_bitmap_font::legacy::BASIC_LEGACY;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::checked_index;
use console_core_screen_orientation::Mounted;

pub const LIT: u32 = 0x00ff_ffff;

pub const DARK: u32 = 0;

const GLYPH: u64 = 8;

const PIXEL_BYTES: u64 = 4;

const COLUMNS_WANTED: u64 = 120;

pub(crate) const DOTS: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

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
  display_shift: u32,
  pixel_count: u64,
  panel: Panel,
  orientation: Orientation,
  picture: Size<u64>,
  scale: u64,
  columns: u64,
  rows: u64,
  next: Cell,
}

#[derive(Debug)]
enum PixelMemory<'a> {
  Buffer(&'a mut [u32]),
  Framebuffer(u64),
}

impl Screen<'static> {
  #[doc = "# Safety"]
  #[doc = "Keep the entire framebuffer mapped, aligned, writable and exclusively available to this screen for its lifetime."]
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
    let count = u64::try_from(pixels.len()).map_err(|_wide| ScreenError::Overflow)?;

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
          display_shift: 0,
          pixel_count: needed,
          panel,
          orientation,
          picture,
          scale,
          columns,
          rows,
          next: Cell { column: 0, row: 0 },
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
    self.next = Cell { column: 0, row: 0 };
    self.clear()
  }

  #[cfg_attr(
    dylint_lib = "explicit001_fallible_result",
    expect(
      explicit001_fallible_result,
      reason = "an already resident frame with an unrepresentable dimension cannot be placed on this panel"
    )
  )]
  pub fn draw_frame<const SIDE: usize>(
    &mut self,
    rows: &[[u32; SIDE]],
  ) -> Result<Presentation, Never> {
    let size = match (u64::try_from(SIDE), u64::try_from(rows.len())) {
      (Ok(width), Ok(height)) => Size { width, height },
      (Err(_), _) | (_, Err(_)) => return Ok(Presentation::Skipped),
    };

    self.draw_rows(
      size,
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

    match Equality::from(u64::try_from(pixels.len()) == Ok(length)) {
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
    for (row, y) in rows.into_iter().zip(first_row..) {
      for (colour, x) in row.into_iter().zip(0_u64..) {
        let Ok(()) = self.fill(
          Point {
            x: left.within_limits_add(x.within_limits_multiply(scale)),
            y: top.within_limits_add(y.within_limits_multiply(scale)),
          },
          colour,
          scale,
        );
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
      column: 0,
      row: self.next.row.within_limits_add(1),
    };

    Ok(())
  }

  fn clear(&mut self) -> Result<(), Never> {
    for index in 0..self.pixel_count {
      let Ok(()) = self.write_pixel(index, DARK);
    }

    Ok(())
  }

  fn write_pixel(&mut self, index: u64, colour: u32) -> Result<(), Never> {
    match ::core::cmp::PartialOrd::partial_cmp(&(index), &(self.pixel_count)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => return Ok(()),
      Some(::core::cmp::Ordering::Less) | None => {}
    }

    match &mut self.mirror {
      Some(mirror) => {
        let Ok(()) = paint_buffer(&mut mirror.live, index, colour);
      }
      None => {}
    }

    self.store_pixel(index, colour)
  }

  fn store_pixel(&mut self, index: u64, original: u32) -> Result<(), Never> {
    let mask = match self.display_shift {
      0 => u32::MAX,
      _ => 0x007f_7f7f,
    };
    let colour = original.wrapping_shr(self.display_shift) & mask;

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
        let Ok(()) = self.clear();
        self.next = Cell { column: 0, row: 0 };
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
          0 => DARK,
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
      // SAFETY: the constructor checked range and alignment, and write_pixel only supplies an in-range address in the exclusively held region.
      unsafe { ptr::with_exposed_provenance_mut::<u32>(at).write_volatile(colour) };
    }
    Err(_wide) => {}
  }

  Ok(())
}

#[must_use]
pub(crate) fn glyph(character: char) -> Result<[u8; 8], Never> {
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
    let Ok(length) = console_core_number_conversion::fixed_index(live.len());

    Ok(
      second
        .reject(|saved| (&length, &saved.len()) != (&count, &live.len()))
        .map(|mut saved| {
          live.fill(DARK);
          saved.fill(DARK);
          Self {
            live,
            saved,
            snapshot: Snapshot::Empty,
          }
        }),
    )
  }

  fn apply(&mut self, action: Capture, screen: &mut Screen<'_>) -> Result<Presentation, Never> {
    match (action, self.snapshot) {
      (Capture::Forget, _) => {
        self.saved.fill(DARK);
        self.snapshot = Snapshot::Empty;
      }
      (Capture::Save, _) => {
        let Ok(()) = self.save();
      }
      (Capture::Show, Snapshot::Empty) => return Ok(Presentation::Skipped),
      (Capture::Show, Snapshot::Saved) => {
        let Ok(()) = self.restore(screen);
      }
    }

    Ok(Presentation::Presented)
  }

  fn save(&mut self) -> Result<(), Never> {
    for (saved, live) in self.saved.iter_mut().zip(&self.live) {
      *saved = *live;
    }

    self.snapshot = Snapshot::Saved;
    Ok(())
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

  #[doc = "Four equal regions in the top twentieth of the picture."]
  #[doc = "Leave the cursor at the first row underneath for the focused control or field."]
  pub fn headings(&mut self, labels: [&str; 4]) -> Result<(), Never> {
    let width = self.columns.div_euclid(4);
    let height = self.rows.div_euclid(20);

    match (width, height) {
      (12.., 2..) => {}
      _ => return Ok(()),
    }

    for (column, label) in (0u64..).zip(labels) {
      let Ok(size) = console_core_number_conversion::fixed_index(label.len());
      let offset = width.within_limits_subtract(size).div_euclid(2);
      self.next = Cell {
        column: column
          .within_limits_multiply(width)
          .within_limits_add(offset),
        row: height.div_euclid(2),
      };
      let Ok(()) = self.print(label);
    }

    self.next = Cell {
      column: 0,
      row: height,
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
