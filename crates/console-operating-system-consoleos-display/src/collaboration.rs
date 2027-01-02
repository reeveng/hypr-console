//! Fixed-cell native text surfaces. The origin is the first visible glyph.
//! Reserve ten pixels above it. Subsequent lines advance by the glyph height
//! plus the same ten pixels for names. Surface coordinates are upright pixels.

extern crate alloc;

use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
pub use console_input_text::{Collaborator, InvalidPresence, Row, TextArea, utf16};
use console_input_text::{LabelSlots, LabelSpace};
use console_program_contract::services::desktop::DrawingSurface;

const TAG_HEIGHT: u64 = 10;
const LETTER: u64 = 8;

pub struct View<'a> {
  pub rows: &'a [Row],
  pub origin: Point<u64>,
  pub cell: Size<u64>,
}

impl View<'_> {
  #[doc = "Draw before glyphs. Supply the caret ink and selection fill for each hue."]
  pub fn paint(
    &self,
    surface: &mut impl DrawingSurface,
    area: &TextArea,
    colours: impl Fn(u16) -> (u32, u32),
  ) -> Result<(), Never> {
    let Ok(peers) = area.collaborators();
    let mut carets = Vec::new();

    for peer in peers {
      let (ink, fill) = colours(peer.hue);
      let Ok(caret) = peer.caret_row(self.rows);

      for (row, index) in self.rows.iter().zip(0_u64..) {
        let Ok(at) = self.position(*row, index);
        let Ok(selection) = peer.selection(*row);

        match selection {
          Some(range) => {
            let from = at(range.start);
            let size = Size {
              width: at(range.end).x.within_limits_subtract(from.x),
              height: self.cell.height,
            };
            let Ok(()) = surface.rectangle(from, size, fill);
          }
          None => {}
        }

        match caret {
          Some(current) if current == *row => {
            carets.push((current, at(peer.head), peer.label, ink))
          }
          Some(_) | None => {}
        }
      }
    }

    let mut tags = LabelSlots::default();
    let Ok(screen) = surface.picture_size();
    let available = screen.width.within_limits_subtract(self.origin.x);

    for (row, at, label, ink) in carets {
      let Ok(()) = surface.rectangle(
        at,
        Size {
          width: 2,
          height: self.cell.height,
        },
        ink,
      );
      let width = label
        .chars()
        .fold(0_u64, |n, _| n.within_limits_add(LETTER));
      let caret = at.x.within_limits_subtract(self.origin.x);
      let Ok(slot) = tags.place(
        row,
        LabelSpace {
          caret,
          width,
          available,
        },
      );

      match slot {
        Some(x) => {
          let mut position = Point {
            x: self.origin.x.within_limits_add(x),
            y: at.y.within_limits_subtract(TAG_HEIGHT),
          };

          for character in label.chars() {
            let Ok(()) = surface.letter(position, character, 1, ink);
            position.x = position.x.within_limits_add(LETTER);
          }
        }
        None => {}
      }
    }

    Ok(())
  }

  fn position(&self, row: Row, index: u64) -> Result<impl Fn(u32) -> Point<u64>, Never> {
    let stride = self.cell.height.within_limits_add(TAG_HEIGHT);
    let y = self
      .origin
      .y
      .within_limits_add(index.within_limits_multiply(stride));

    Ok(move |at: u32| {
      let offset = u64::from(at.within_limits_subtract(row.start));
      let x = self
        .origin
        .x
        .within_limits_add(offset.within_limits_multiply(self.cell.width));
      Point { x, y }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_program_contract::services::desktop::Presentation;

  #[derive(Default)]
  struct Surface {
    letters: Vec<(Point<u64>, char, u32)>,
    rectangles: Vec<(Point<u64>, Size<u64>, u32)>,
  }

  impl DrawingSurface for Surface {
    fn picture_size(&self) -> Result<Size<u64>, Never> {
      Ok(Size {
        width: 80,
        height: 64,
      })
    }

    fn magnification(&self) -> Result<u64, Never> {
      Ok(1)
    }

    fn messages_below(&mut self, _: Point<u64>, _: u32) -> Result<Presentation, Never> {
      Ok(Presentation::Discarded)
    }

    fn graphics(&self) -> Result<Presentation, Never> {
      Ok(Presentation::Presented)
    }

    fn rectangle(
      &mut self,
      origin: Point<u64>,
      size: Size<u64>,
      colour: u32,
    ) -> Result<(), Never> {
      self.rectangles.push((origin, size, colour));
      Ok(())
    }

    fn letter(
      &mut self,
      origin: Point<u64>,
      character: char,
      _: u64,
      colour: u32,
    ) -> Result<(), Never> {
      self.letters.push((origin, character, colour));
      Ok(())
    }
  }

  #[test]
  fn shared_wrap_boundary_draws_distinct_names_above_the_visible_carets()
  -> Result<(), InvalidPresence> {
    let Ok(mut area) = TextArea::holding("a👋🏽bc");
    area.set_collaborators(&[
      Collaborator {
        label: "A",
        hue: 10,
        anchor: 0,
        head: 2,
      },
      Collaborator {
        label: "B",
        hue: 20,
        anchor: 4,
        head: 2,
      },
    ])?;
    let first = Row {
      start: 0,
      end: 2,
      paragraph: 0,
    };
    let second = Row {
      start: 2,
      end: 4,
      paragraph: 0,
    };
    let view = View {
      rows: &[first, second],
      origin: Point { x: 8, y: 10 },
      cell: Size {
        width: 8,
        height: 8,
      },
    };
    let mut surface = Surface::default();
    let palette = |hue: u16| (u32::from(hue), 1);
    let Ok(()) = view.paint(&mut surface, &area, palette);
    let left = Point { x: 8, y: 10 };
    let right = Point { x: 8, y: 28 };
    let fill = Size {
      width: 16,
      height: 8,
    };
    let caret = Size {
      width: 2,
      height: 8,
    };
    assert_eq!(
      surface.rectangles,
      [
        (left, fill, 1),
        (right, fill, 1),
        (right, caret, 10),
        (right, caret, 20)
      ]
    );
    assert_eq!(
      surface.letters,
      [
        (Point { x: 8, y: 18 }, 'A', 10),
        (Point { x: 16, y: 18 }, 'B', 20)
      ]
    );

    let scrolled = View {
      rows: &[second],
      ..view
    };
    let mut next = Surface::default();
    let Ok(()) = scrolled.paint(&mut next, &area, palette);
    assert_eq!(
      next.rectangles,
      [(left, fill, 1), (left, caret, 10), (left, caret, 20)]
    );
    assert_eq!(
      next.letters,
      [
        (Point { x: 8, y: 0 }, 'A', 10),
        (Point { x: 16, y: 0 }, 'B', 20)
      ]
    );
    Ok(())
  }
}
