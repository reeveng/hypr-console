//! Lay out button strips and paint each button with its matching target.

use super::Span;
use super::measurement::MeasuredRow;
use super::row::Lit;
use super::{
  Band, CARD_EDGE, FINGER, Highlight, HitRegion, Lands, NO_ROOM, Opened, PRESS_WIDE, SWATCH_EDGE,
  Standing, TAB_ROUND, font, glyphs, width,
};
use crate::strip;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Round, Shape, Text, Weight};

pub(super) struct Button<'a> {
  pub(super) at: Point<i32>,
  pub(super) size: Size<u32>,
  pub(super) said: &'a str,
  pub(super) measured: Size<u32>,
  pub(super) lands: Lands,
  pub(super) stood: Highlight,
}

pub(super) fn button(
  button: Button<'_>,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, HitRegion), Never> {
  let state = match button.stood {
    Highlight::Yes => strip::Control::Focused,
    Highlight::No => strip::Control::Ready,
  };
  let Ok((panel, words)) = strip::control(
    button.at,
    button.size,
    (button.said, button.measured),
    state,
    wearing,
  );

  Ok((
    vec![Shape::Panel(panel), Shape::Text(words)],
    HitRegion {
      lands: button.lands,
      panel,
    },
  ))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ButtonStrip {
  pub(super) band: Band,
  pub(super) span: Span,
  pub(super) standing: Standing,
  pub(super) lit: Lit,
}

fn press_edge(
  stood: Highlight,
  style: crate::page::ButtonStyle,
  original: Edge,
  wearing: &Wearing,
) -> Result<Edge, Never> {
  use crate::page::ButtonStyle;

  let edge = match (stood, style) {
    (Highlight::Yes, ButtonStyle::Filled) => Edge::Of {
      wide: CARD_EDGE,
      color: wearing.night,
    },
    (Highlight::Yes, ButtonStyle::Gray | ButtonStyle::Tinted) | (Highlight::No, _) => original,
  };

  Ok(edge)
}

fn swatch_edge(
  stood: Highlight,
  active: crate::page::Active,
  wearing: &Wearing,
) -> Result<Edge, Never> {
  Ok(match (stood, active) {
    (Highlight::Yes, _) => Edge::Of {
      wide: SWATCH_EDGE.within_limits_multiply(2),
      color: wearing.pink,
    },
    (Highlight::No, crate::page::Active::Yes) => Edge::Of {
      wide: SWATCH_EDGE,
      color: wearing.text,
    },
    (Highlight::No, crate::page::Active::No) => Edge::None,
  })
}

struct PressLayout {
  each: i32,
  first: i32,
  gap: i32,
  corner: i32,
  top: i32,
  size: Size<u32>,
}

impl PressLayout {
  fn measure(strip: ButtonStrip, buttons: &crate::page::Across) -> Result<Self, Never> {
    let Ok(many) = fitted::<_, i32>(
      buttons
        .presses
        .iter()
        .reject(|press| press.placed != crate::page::Placed::Among)
        .count(),
    );
    let gap = strip::GAP.within_limits_multiply(2);
    let room = strip.span.to.within_limits_subtract(strip.span.from);
    let spacing = many
      .within_limits_subtract(1)
      .max(0)
      .within_limits_multiply(gap);

    let each = match buttons.presses.first().map(|press| press.face) {
      Some(crate::page::Face::Swatch(_)) => FINGER,
      Some(crate::page::Face::Glyph(_)) | None => PRESS_WIDE,
      Some(crate::page::Face::Written(_)) => {
        match room.within_limits_subtract(spacing).checked_div(many) {
          Some(shared) => shared.max(PRESS_WIDE),
          None => PRESS_WIDE,
        }
      }
    };
    let whole = many.within_limits_multiply(each).within_limits_add(spacing);
    let first = strip.span.from.within_limits_add(
      room
        .within_limits_subtract(whole)
        .max(0)
        .within_limits_divide(2),
    );
    let Ok(wide) = width(each);
    let Ok(tall) = width(strip.band.height.within_limits_subtract(gap));

    Ok(Self {
      each,
      first,
      gap,
      corner: strip.span.to.within_limits_subtract(each),
      top: strip.band.top.within_limits_add(strip::GAP),
      size: Size {
        width: wide,
        height: tall,
      },
    })
  }

  fn position(&self, placed: crate::page::Placed, step: &mut i32) -> Result<Point<i32>, Never> {
    let x = match placed {
      crate::page::Placed::Among => {
        let stride = self.each.within_limits_add(self.gap);
        let across = self
          .first
          .within_limits_add(step.within_limits_multiply(stride));
        *step = step.within_limits_add(1);

        across
      }
      crate::page::Placed::Frame => self.corner,
    };

    Ok(Point { x, y: self.top })
  }
}

pub(super) fn press_shapes(
  strip_of: &crate::page::Across,
  measured_row: &MeasuredRow,
  strip: ButtonStrip,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(layout) = PressLayout::measure(strip, strip_of);
  let mut step = 0;

  for (at, press) in strip_of.presses.iter().enumerate() {
    let Ok(which) = fitted::<_, u32>(at);
    let Ok(position) = layout.position(press.placed, &mut step);
    let base = console_core_shapes::Panel {
      at: position,
      size: layout.size,
      round: Round(TAB_ROUND),
      fill: wearing.night,
      edge: Edge::None,
    };
    let stood = match (strip.lit, which == strip.standing.press) {
      (Lit::Row, true) => Highlight::Yes,
      (Lit::Row, false) | (Lit::Beside | Lit::No, _) => Highlight::No,
    };
    let Ok((panel, label)) = draw_press(
      base,
      press,
      measured_row.presses.get(at),
      (stood, strip.standing.opened),
      wearing,
    );
    shapes.push(Shape::Panel(panel));
    shapes.extend(label.map(Shape::Text));
    touching.push(HitRegion {
      lands: Lands::ButtonPress {
        row: strip.standing.at,
        which,
      },
      panel: match press.face {
        crate::page::Face::Swatch(_) => base,
        crate::page::Face::Glyph(_) | crate::page::Face::Written(_) => panel,
      },
    });
  }

  Ok((shapes, touching))
}

fn draw_press(
  base: console_core_shapes::Panel,
  press: &crate::page::ButtonPress,
  measurement: Option<&Size<u32>>,
  (stood, opened): (Highlight, Opened),
  wearing: &Wearing,
) -> Result<(console_core_shapes::Panel, Option<Text>), Never> {
  use crate::page::Face;

  let (label, typeface) = match press.face {
    Face::Swatch(color) => {
      let Ok(edge) = swatch_edge(stood, press.now, wearing);
      let swatch = console_core_shapes::Panel {
        fill: color,
        edge,
        ..base
      };
      return Ok((swatch, None));
    }
    Face::Written(says) => {
      let Ok(title) = font(TextStyle::Title);
      (says, title)
    }
    Face::Glyph(icon) => {
      let Ok(glyph) = press_glyph(icon, opened);
      let Ok(symbols) = glyphs();
      (glyph, symbols)
    }
  };
  let Ok((panel, ink)) = press_face(base, press, stood, wearing);
  let measured = match measurement {
    Some(size) => *size,
    None => NO_ROOM,
  };
  let Ok(words) = strip::centred((label, measured), &panel, Weight::Plain, typeface, ink);

  Ok((panel, Some(words)))
}

fn press_glyph(icon: crate::icons::Icon, opened: Opened) -> Result<&'static str, Never> {
  use crate::icons::Icon;

  match (icon, opened) {
    (Icon::FullScreen, Opened::Expanded) => Icon::LeaveFullScreen.glyph(),
    (other, Opened::Expanded | Opened::No) => other.glyph(),
  }
}

fn resting_press_colors(
  press: &crate::page::ButtonPress,
  wearing: &Wearing,
) -> Result<(Oklch, Oklch), Never> {
  use crate::page::{Active, ButtonStyle};

  match (press.now, press.style) {
    (_, ButtonStyle::Filled) => strip::Control::Primary.colors(wearing),
    (Active::Yes, ButtonStyle::Gray) => Ok((wearing.night, wearing.pink)),
    (Active::Yes, ButtonStyle::Tinted) => Ok((wearing.ground, wearing.pink)),
    (Active::No, ButtonStyle::Gray) => strip::Control::Ready.colors(wearing),
    (Active::No, ButtonStyle::Tinted) => Ok((wearing.ground, wearing.text)),
  }
}

pub(super) fn press_face(
  panel: console_core_shapes::Panel,
  press: &crate::page::ButtonPress,
  stood: Highlight,
  wearing: &Wearing,
) -> Result<(console_core_shapes::Panel, Oklch), Never> {
  let Ok((fill, ink)) = match stood {
    Highlight::Yes => strip::Control::Focused.colors(wearing),
    Highlight::No => resting_press_colors(press, wearing),
  };
  let Ok(edge) = press_edge(stood, press.style, panel.edge, wearing);

  Ok((
    console_core_shapes::Panel {
      fill,
      edge,
      ..panel
    },
    ink,
  ))
}
