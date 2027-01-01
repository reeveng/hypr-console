//! Everything this desktop can put on a screen, said without a screen.
//!
//! A toolkit decides what fits, what order a press moves in, what a press means
//! and what color a thing is, and all four are answered elsewhere in this tree
//! already. What was left was a second copy of the answers, held in widgets. So
//! what stands in for the toolkit is not a smaller toolkit: it is this, a list
//! of the shapes this machine can ever draw, closed and matched over. An engine
//! for arbitrary arrangement is a larger thing than the one it replaces, and an
//! element holding its own mutable state is what the `programs.md` note in
//! Orbit exists to forbid, arriving dressed as a widget.
//!
//! The list is short because it was derived rather than designed. The
//! notification card -- a bordered box, a bold line, a wrapped line under it,
//! and a bar with a fill in it -- is two shapes and no more: a rounded panel
//! that may carry an edge, and a run of words that wraps into a width. The bar
//! is two panels. Whether the list is still two by the time the tab strip and
//! the rows arrive is the question, and 016 is what asks it: a third variant
//! here is a compile error at every match, which is the announcement.
//!
//! **A color here is `Oklch` and never channels.** The palette is declared as
//! a hue and how much of it, the engine fits the lightness against measured
//! contrast floors, and every file this desktop writes for a foreign program is
//! a conversion out of that. Our own surfaces are the first ones that did not
//! have to convert, so they do not: a shape carries the color in the space it
//! was decided in, and the channels happen in the last inch, inside the thing
//! holding the rasterizer. What that buys is the arithmetic -- lifting a row under the
//! highlight, dropping a label that cannot be pressed -- staying perceptual
//! rather than being done to three bytes that do not mean anything on their own.
//!
//! **A run of words carries the face it is set in.** The bar drew the argument
//! for it: a clock in the letters this desktop reads and an icon beside it in
//! the only cut of the Nerd Font whose glyphs sit in one cell, in one frame. A
//! font handed to whatever is drawing would have been one font for the whole
//! surface, which is a second place deciding something the shape already knows.
//! So it is here, beside the weight, and nothing above has to sort its shapes
//! by face before it draws them.
//!
//! **A font's height is in logical pixels.** The layout uses the same units
//! as the shapes around it. Rasterization applies the display scale later,
//! which leaves measurement independent of the screen it will be drawn on.
//!
//! **A picture is bytes somebody else decoded.** The third variant is the one
//! 016 was written to ask about, and what it carries is the argument for it:
//! not a path, which would make the thing holding the rasterizer open files and work out
//! formats, and not a handle to a toolkit's image, which is the widget coming
//! back in. It carries the pixels and the geometry they are drawn into, so what
//! decodes is the program that was already decoding -- the panel's picture
//! store, off the loop that draws -- and what is placed here can be asserted
//! with no file and no screen.
//!
//! **A clip is a shape in the list, not a box around some of it.** A list of
//! rows scrolls under the tabs above it and off the bottom of the card, and a
//! row half in view has to be drawn as the half that is. Leaving it out, which
//! is what a list with no clip can do, is a list whose first and last rows
//! vanish the moment a scroll stops on anything but a row's edge. A clip that
//! held its shapes inside it would hide every row from the tests that look for
//! a row's words in the list, so it is flat instead: one clip starts, what
//! follows is cut to it, and the next one lifts it.
//!
//! **Nothing here measures.** How tall a wrapped line is, is the one thing
//! placement cannot work out for itself, and it is the only thing a screen is
//! needed for. So a height arrives as a number someone else measured and this
//! crate places against it, which is what lets a placement be asserted with no
//! compositor in the room while the measuring is checked where there is one. A
//! measurement kept in the state is the first thing that would undo that.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_color::Oklch;
use console_core_geometry::{Bounds, Containment, Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;

mod picture;

pub use picture::{Cropped, Picture, PictureGeometry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Round(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edge {
  Of { wide: u32, color: Oklch },
  None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Panel {
  pub at: Point<i32>,
  pub size: Size<u32>,
  pub round: Round,
  pub fill: Oklch,
  pub edge: Edge,
}

pub use console_core_fonts::{Font, Weight};

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
  pub at: Point<i32>,
  pub width: u32,
  pub said: String,
  pub weight: Weight,
  pub font: Font,
  pub ink: Oklch,
}

pub type Pixels = console_core_pixel_buffers::StridedPixels;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
  pub from: Point<i32>,
  pub to: Point<i32>,
  pub width: u32,
  pub color: Oklch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clip {
  To { at: Point<i32>, size: Size<u32> },
  Lifted,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
  Panel(Panel),
  Text(Text),
  Picture(Picture),
  Cropped(Cropped),
  Line(Line),
  Clip(Clip),
}

pub fn hover_indicator(
  at: Point<i32>,
  size: Size<u32>,
  (accent, edge): (Oklch, Oklch),
) -> Result<[Shape; 2], Never> {
  let Ok(wide) = width(size.width);
  let Ok(tall) = width(size.height);
  let inset = 6.min(wide.within_limits_divide(4));
  let y = at
    .y
    .within_limits_add(tall.within_limits_subtract(4).max(0));
  let from = Point {
    x: at.x.within_limits_add(inset),
    y,
  };
  let to = Point {
    x: at.x.within_limits_add(wide.within_limits_subtract(inset)),
    y,
  };

  Ok([
    Shape::Line(Line {
      from,
      to,
      width: 4,
      color: edge,
    }),
    Shape::Line(Line {
      from,
      to,
      width: 2,
      color: accent,
    }),
  ])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
  Yes,
  No,
}

impl From<bool> for Covers {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Panel {
  pub fn bounds(&self) -> Result<Bounds<i32>, Never> {
    let Ok(rectangle) = Rectangle::from_pixels(self.at, self.size);
    rectangle.bounds()
  }

  pub fn focus_outline(&self, color: Oklch) -> Result<[Line; 4], Never> {
    let Ok(rectangle) = Rectangle::from_pixels(self.at, self.size);
    let focus = Rectangle {
      size: Size {
        width: rectangle.size.width.within_limits_subtract(1),
        height: rectangle.size.height.within_limits_subtract(1),
      },
      ..rectangle
    };
    let Ok(end) = focus.end();
    let left = self.at.x.within_limits_add(1);
    let top = self.at.y.within_limits_add(1);
    let right = end.x.max(left);
    let bottom = end.y.max(top);
    let corners = [
      Point { x: left, y: top },
      Point { x: right, y: top },
      Point {
        x: right,
        y: bottom,
      },
      Point { x: left, y: bottom },
    ];
    let [first, second, third, fourth] = corners;

    Ok(
      [
        (first, second),
        (second, third),
        (third, fourth),
        (fourth, first),
      ]
      .map(|(from, to)| Line {
        from,
        to,
        width: 2,
        color,
      }),
    )
  }

  pub fn covers(&self, at: Point<i32>) -> Result<Covers, Never> {
    let Ok(bounds) = self.bounds();
    let Ok(inside) = bounds.contains(at);
    Ok(match inside {
      Containment::Inside => Covers::Yes,
      Containment::Outside => Covers::No,
    })
  }
}

pub fn panels(shapes: &[Shape]) -> Result<Vec<Panel>, Never> {
  Ok(
    shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Panel(panel) => Some(*panel),
        Shape::Text(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      })
      .collect(),
  )
}

pub fn text_runs(shapes: &[Shape]) -> Result<impl Iterator<Item = &Text>, Never> {
  Ok(shapes.iter().flat_map(|shape| match shape {
    Shape::Text(text) => Some(text),
    Shape::Panel(_) | Shape::Picture(_) | Shape::Cropped(_) | Shape::Line(_) | Shape::Clip(_) => {
      None
    }
  }))
}

pub fn texts(shapes: &[Shape]) -> Result<Vec<Text>, Never> {
  let Ok(runs) = text_runs(shapes);
  Ok(runs.cloned().collect())
}

fn width(many: u32) -> Result<i32, Never> {
  fitted(many)
}

#[cfg(test)]
mod tests {
  use super::*;

  const PANEL: Panel = Panel {
    at: Point { x: 10, y: 20 },
    size: Size {
      width: 100,
      height: 40,
    },
    round: Round(4),
    fill: Oklch::BLACK,
    edge: Edge::None,
  };

  #[test]
  fn a_press_on_a_panel_is_on_it_and_a_press_past_its_far_edge_is_not() {
    assert_eq!(PANEL.covers(Point { x: 10, y: 20 }), Ok(Covers::Yes));
    assert_eq!(PANEL.covers(Point { x: 109, y: 59 }), Ok(Covers::Yes));
    assert_eq!(PANEL.covers(Point { x: 110, y: 40 }), Ok(Covers::No));
    assert_eq!(PANEL.covers(Point { x: 50, y: 60 }), Ok(Covers::No));
  }

  #[test]
  fn a_press_before_a_panel_is_not_on_it_either_way_round() {
    assert_eq!(PANEL.covers(Point { x: 9, y: 20 }), Ok(Covers::No));
    assert_eq!(PANEL.covers(Point { x: 10, y: 19 }), Ok(Covers::No));
  }

  #[test]
  fn a_panel_of_nothing_covers_nothing_rather_than_its_own_corner() {
    let none = Panel {
      size: Size {
        width: 0,
        height: 0,
      },
      ..PANEL
    };

    assert_eq!(none.covers(Point { x: 10, y: 20 }), Ok(Covers::No));
  }
}
