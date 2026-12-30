//! Check pixels from QEMU independently of the guest renderer. Both panels
//! have a 2560 by 1600 upright picture. PPM stores rows in physical order.
use super::{Failure, index};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;

pub(super) enum Panel {
  Rotated,
  Landscape,
}

struct Document<'a> {
  title: &'a str,
  value: &'a str,
}

struct Picture<'a> {
  pixels: &'a [u8],
  panel: Panel,
}

type Colour = [u8; 3];
const INK: Colour = [0x10, 0x13, 0x24];
const PANEL: Colour = [0x21, 0x26, 0x40];
const PAPER: Colour = [0xf2, 0xf1, 0xfc];
const GOLD: Colour = [0xfa, 0xd0, 0x8e];
const CARET: Colour = [0x83, 0xe7, 0xc4];

fn colour(bits: u8, [lit, dark]: [Colour; 2]) -> Result<Colour, console_core_never::Never> {
  Ok(match bits {
    0 => dark,
    _ => lit,
  })
}

pub(super) fn count(pixels: &[u8], panel: Panel, text: &str) -> Result<u32, Failure> {
  let picture = Picture { pixels, panel };

  match text {
    "ConsoleOS" => return picture.single([160, 198], 10, [PAPER, [0x23, 0x24, 0x42]], text),
    "I: Install Probe"
    | "P: Probe v1 | U: Update | X: Close | R: Remove"
    | "P: Probe v2 | X: Close | R: Remove" => {
      return picture.single([224, 708], 4, [PAPER, PANEL], text);
    }
    "Page 1 - Local guide - use Down to read more" => {
      return picture.guide("Local guide - use Down to read more");
    }
    "Page 2 - Each field keeps its own input" => {
      return picture.guide("Each field keeps its own input");
    }
    "Page 3 - F1 returns to the editor" => return picture.guide("F1 returns to the editor"),
    _ => {}
  }

  picture.status(text)
}

impl Picture<'_> {
  fn status(&self, text: &str) -> Result<u32, Failure> {
    let (x, highlight, tab) = match text {
      "Opened Network panel" => (208, [0x83, 0xe7, 0xc4], "Network"),
      "Opened Sound panel" => (848, [0x8b, 0xc4, 0xf9], "Sound"),
      "Opened Power panel" => (1488, GOLD, "Battery"),
      "Opened Clock panel" => (2128, [0xf4, 0xa7, 0xc7], "Clock"),
      _ => return self.content(text),
    };
    self.single([x, 24], 4, [INK, highlight], tab)
  }

  fn single(
    &self,
    at: [u32; 2],
    scale: u32,
    colours: [Colour; 2],
    text: &str,
  ) -> Result<u32, Failure> {
    let found = self.label(at, scale, colours, text)?;
    Ok(u32::from(found == Equality::Equal))
  }

  fn guide(&self, text: &str) -> Result<u32, Failure> {
    self.single([160, 392], 4, [GOLD, PANEL], text)
  }

  fn content(&self, text: &str) -> Result<u32, Failure> {
    for (prefix, title) in [
      ("Editor [", "Editor"),
      ("Reader [", "Reader"),
      ("Document [", "Reader"),
    ] {
      let field = text.strip_prefix(prefix);

      match field {
        Some(value) => return self.document(Document { title, value }),
        None => {}
      }
    }

    match text.bytes().next() {
      Some(b'0'..=b'9') => self.single([160, 548], 6, [PAPER, PANEL], text),
      Some(_) | None => self.messages(text),
    }
  }

  fn document(&self, Document { title, value }: Document<'_>) -> Result<u32, Failure> {
    let found = self.label([564, 162], 8, [PAPER, INK], title)?;

    match found {
      Equality::Unequal => Ok(0),
      Equality::Equal => self.lines(value),
    }
  }

  fn lines(&self, value: &str) -> Result<u32, Failure> {
    for (y, line) in (500..960).step_by(72).zip(value.split('\n')) {
      let found = self.field(y, line)?;

      match found {
        Equality::Unequal => return Ok(0),
        Equality::Equal => {}
      }
    }

    Ok(1)
  }

  fn messages(&self, text: &str) -> Result<u32, Failure> {
    let mut count = 0u32;

    for y in (1344..1600).step_by(16) {
      let hits = self.single([96, y], 2, [[255; 3], INK], text)?;
      count = count.within_limits_add(hits);
    }

    Ok(count)
  }

  fn pixel(&self, [x, y]: [u32; 2]) -> Result<&[u8], Failure> {
    let position = match self.panel {
      Panel::Rotated => 2559u32
        .within_limits_subtract(x)
        .within_limits_multiply(1600)
        .within_limits_add(y),
      Panel::Landscape => y.within_limits_multiply(2560).within_limits_add(x),
    };
    let Ok(start) = index(position.within_limits_multiply(3));
    self
      .pixels
      .get(start..)
      .and_then(|tail| tail.get(..3))
      .ok_or_else(|| Failure::from("pixel outside guest image"))
  }

  fn field(&self, y: u32, value: &str) -> Result<Equality, Failure> {
    let text = match value.strip_suffix(']') {
      Some(closed) => closed,
      None => return self.label([160, y], 4, [PAPER, PANEL], value),
    };
    let found = self.label([160, y], 4, [PAPER, PANEL], text)?;

    match found {
      Equality::Unequal => Ok(Equality::Unequal),
      Equality::Equal => self.caret(text, y),
    }
  }

  fn caret(&self, text: &str, y: u32) -> Result<Equality, Failure> {
    let end = text.bytes().fold(160u32, |x, _| x.within_limits_add(32));
    let cursor = self.pixel([end, y])?;
    Ok(Equality::from(cursor == CARET))
  }

  fn block(
    &self,
    [left, top]: [u32; 2],
    scale: u32,
    expected: Colour,
  ) -> Result<Equality, Failure> {
    for dy in 0..scale {
      for dx in 0..scale {
        let pixel = self.pixel([left.within_limits_add(dx), top.within_limits_add(dy)])?;

        match Equality::from(pixel == expected) {
          Equality::Unequal => return Ok(Equality::Unequal),
          Equality::Equal => {}
        }
      }
    }

    Ok(Equality::Equal)
  }

  fn label(
    &self,
    [mut x, y]: [u32; 2],
    scale: u32,
    colours: [Colour; 2],
    text: &str,
  ) -> Result<Equality, Failure> {
    for code in text.bytes() {
      let found = self.glyph([x, y], scale, colours, code)?;

      match found {
        Equality::Unequal => return Ok(found),
        Equality::Equal => {}
      }

      x = x.within_limits_add(scale.within_limits_multiply(8));
    }

    Ok(Equality::Equal)
  }

  fn glyph(
    &self,
    [x, y]: [u32; 2],
    scale: u32,
    colours: [Colour; 2],
    code: u8,
  ) -> Result<Equality, Failure> {
    let Ok(offset) = index(code);
    let rows = console_core_bitmap_font::legacy::BASIC_LEGACY
      .get(offset)
      .ok_or("missing test glyph")?;

    for (down, row) in (0u32..).zip(rows) {
      let top = y.within_limits_add(down.within_limits_multiply(scale));
      let found = self.row([x, top], scale, colours, *row)?;

      match found {
        Equality::Unequal => return Ok(found),
        Equality::Equal => {}
      }
    }

    Ok(Equality::Equal)
  }

  fn row(
    &self,
    [x, top]: [u32; 2],
    scale: u32,
    colours: [Colour; 2],
    row: u8,
  ) -> Result<Equality, Failure> {
    for (across, mask) in (0u32..).zip([1, 2, 4, 8, 16, 32, 64, 128]) {
      let left = x.within_limits_add(across.within_limits_multiply(scale));
      let Ok(expected) = colour(row & mask, colours);
      let found = self.block([left, top], scale, expected)?;

      match found {
        Equality::Unequal => return Ok(found),
        Equality::Equal => {}
      }
    }

    Ok(Equality::Equal)
  }
}
