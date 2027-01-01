//! Build shapes and hit regions for one visible row.

use super::Span;
use super::buttons::{Button, button};
use super::buttons::{ButtonStrip, press_shapes};
use super::controls::{
  Bars, Inked, Nudge, bar_shapes, bars, cell_shapes, level_shapes, nudge_shapes, picker_shapes,
  slider_shapes, switch_shapes,
};
use super::headlines::{headline_shapes, trailing_headline_shapes};
use super::labels::{measured_in, row_label};
use super::measurement::{Measured, MeasuredRow, RowIdentity, cached_measurement, weight_of};
use super::pictures::{
  beside_the_words, looked_at, place_picture, said_over, sharper_room, shown, zoomed_in,
};
use super::{
  BETWEEN_ROWS, Band, CARD_EDGE, Card, FINGER, Highlight, HitRegion, INSIDE_A_ROW, Inks, Lands,
  Moving, Opened, Panelled, ROW_ROUND, SELECTED_MARK, Selected, Standing, font, glyphs,
  inside_left, inside_right, middle, width,
};
use crate::page::{Beside, Control, Heading, Holds, Picture, Progress, Row, Wears};
use crate::{marks, strip};
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_fonts::{EM, TextStyle};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Round, Shape, Text, Weight};
use console_draw_painting::Run;
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const LEVEL_SAID: u32 = (EM * 28 / 9).unsigned_abs();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lit {
  Row,
  Beside,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Line {
  pub(super) row: u32,
  pub(super) top: i32,
  pub(super) height: i32,
  pub(super) far: i32,
  pub(super) ink: Oklch,
}

fn row_shapes(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  measured: &Measured,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok(RowSurface {
    frame,
    lit,
    ink,
    quiet,
    words_x,
    moving,
  }) = row_surface(row, (band, card), standing, wearing, &mut shapes);
  let RowFrame {
    top,
    tall,
    left,
    size,
    ..
  } = frame;
  let box_wide = size.width;

  let Ok(far) = row_end(
    row,
    (&frame, standing),
    (lit, quiet),
    (measured, wearing),
    RowDrawing {
      shapes: &mut shapes,
      touching: &mut touching,
    },
  );

  let Ok(far_2) = selected_mark(
    &mut shapes,
    standing.selected,
    Band { top, height: tall },
    (far, lit),
    wearing,
  );

  let text = RowText {
    band: Band { top, height: tall },
    words_x,
    far: far_2,
    width: box_wide,
    lit,
    ink,
    quiet,
  };

  match (standing.stacked, &row.buttons) {
    (Some(stacked), None) => {
      let Ok(()) = stacked.draw(row, text, &mut shapes);
      return Panelled::row(shapes, touching, moving);
    }
    (Some(_), Some(_)) | (None, _) => {}
  }

  let output = RowDrawing {
    shapes: &mut shapes,
    touching: &mut touching,
  };
  let Ok(()) = row_content(
    row,
    standing,
    (text, left),
    (card, measured, wearing),
    output,
  );
  Panelled::row(shapes, touching, moving)
}

fn row_content(
  row: &Row,
  standing: Standing,
  (text, left): (RowText, i32),
  (card, measured, wearing): (&Card, &Measured, &Wearing),
  drawing: RowDrawing<'_>,
) -> Result<(), Never> {
  let Ok(wide) = fitted::<i32, u32>(card.width);
  let mut checkout = measured.rows.try_borrow_mut();
  let mut fallback = BTreeMap::new();
  let rows = match checkout.as_deref_mut() {
    Ok(cached) => cached,
    Err(_another_view_holds_the_cache) => &mut fallback,
  };
  let Ok(identity) = RowIdentity::of(row, u64::from(standing.at));
  let Ok(measured_row_2) = cached_measurement(rows, row, identity, wide);

  match &row.buttons {
    Some(across) => {
      let strip = ButtonStrip {
        band: text.band,
        span: Span {
          from: left,
          to: text.far.within_limits_add(INSIDE_A_ROW),
        },
        standing,
        lit: text.lit,
      };
      let Ok((drawn, reached)) = press_shapes(across, measured_row_2, strip, wearing);

      drawing.shapes.extend(drawn);
      drawing.touching.extend(reached);
      Ok(())
    }
    None => row_words((row, measured_row_2), standing, text, wearing, drawing),
  }
}

fn row_end(
  row: &Row,
  (frame, standing): (&RowFrame, Standing),
  (lit, quiet): (Lit, Oklch),
  (measured, wearing): (&Measured, &Wearing),
  drawing: RowDrawing<'_>,
) -> Result<i32, Never> {
  let RowDrawing { shapes, touching } = drawing;
  let RowFrame {
    top, tall, right, ..
  } = *frame;
  let box_tall = frame.size.height;
  let mut far = right.within_limits_subtract(INSIDE_A_ROW);
  let Ok(wears) = crate::page::wears(row);

  match wears {
    Wears::WhatElse => {
      let Ok((drawn, reached)) = button(
        Button {
          at: Point {
            x: right.within_limits_subtract(FINGER),
            y: top,
          },
          size: Size {
            width: FINGER.unsigned_abs(),
            height: box_tall,
          },
          said: marks::ELSE,
          measured: measured.marks.offers,
          lands: Lands::Else(standing.at),
          stood: {
            let Ok(selected_lit) = row_shapes_lit(lit);
            selected_lit
          },
        },
        wearing,
      );

      shapes.extend(drawn);
      touching.push(reached);

      far = right
        .within_limits_subtract(FINGER)
        .within_limits_subtract(strip::GAP.within_limits_multiply(3));
    }
    Wears::None => {}
  }

  match row.opens.then_some(measured.marks.into) {
    Some(arrow) => {
      let Ok(into_wide) = fitted::<u32, i32>(arrow.width);
      let Ok(down) = middle(Band { top, height: tall }, arrow);

      let Ok(face_body) = font(TextStyle::Body);

      shapes.push(Shape::Text(Text {
        at: Point {
          x: far.within_limits_subtract(into_wide),
          y: down,
        },
        width: arrow.width.within_limits_add(2),
        said: marks::INTO.to_string(),
        weight: Weight::Plain,
        font: face_body,
        ink: quiet,
      }));

      far = far
        .within_limits_subtract(into_wide)
        .within_limits_subtract(strip::GAP.within_limits_multiply(3));
    }
    None => {}
  }

  Ok(far)
}

fn row_shapes_lit(lit: Lit) -> Result<Highlight, Never> {
  Ok(match lit {
    Lit::Beside => Highlight::Yes,
    Lit::Row | Lit::No => Highlight::No,
  })
}

struct RowFrame {
  top: i32,
  tall: i32,
  left: i32,
  right: i32,
  size: Size<u32>,
}

struct RowSurface {
  frame: RowFrame,
  lit: Lit,
  ink: Oklch,
  quiet: Oklch,
  words_x: i32,
  moving: Option<Moving>,
}

fn row_surface(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<RowSurface, Never> {
  let Ok(looked) = looked_at(&row.picture);
  let Ok(bleeds) = row_surface_bleeds(standing, looked);
  let Ok(frame) = row_frame(bleeds, band, card);
  let RowFrame {
    left, top, tall, ..
  } = frame;
  let Size {
    width: box_wide,
    height: box_tall,
  } = frame.size;
  let Ok(heading) = row.heading();
  let Ok((lit, tone)) = row_surface_lit(standing);
  let Ok(row_colors) = tone.colors(wearing);
  let Ok(ground) = row_surface_ground(wearing, heading, lit, &row_colors);

  let Ok(ground_2) = row_surface_for_ground(row, bleeds, ground);

  match ground_2 {
    Some((fill, edge)) => shapes.push(Shape::Panel(console_core_shapes::Panel {
      at: Point { x: left, y: top },
      size: Size {
        width: box_wide,
        height: box_tall,
      },
      round: Round(ROW_ROUND),
      fill,
      edge,
    })),
    None => {}
  }

  let Ok(progress) = row.progress();
  let Ok((ink, quiet)) = row_surface_ink(heading, lit, &row_colors, progress);

  let Ok(taken) = beside_the_words(&row.picture);
  let words_x = left
    .within_limits_add(INSIDE_A_ROW)
    .within_limits_add(taken);
  let Ok(shown) = shown(&row.picture);

  match shown {
    Some(pixels) => {
      let Ok(square) = fitted::<i32, u32>(strip::PICTURE);

      let Ok(picture) = console_core_shapes::Picture::rectangular(
        Point {
          x: left
            .within_limits_add(INSIDE_A_ROW)
            .within_limits_subtract(strip::GAP),
          y: top.within_limits_add(
            tall
              .within_limits_subtract(strip::PICTURE)
              .within_limits_divide(2),
          ),
        },
        Size {
          width: square,
          height: square,
        },
        pixels,
      );
      shapes.push(Shape::Picture(picture));
    }
    None => {
      let Ok(named) = named_shapes(&row.picture, Band { top, height: tall }, left, lit, wearing);

      shapes.extend(named);
    }
  }

  let Ok(moving) = row_moving((looked, bleeds), &frame, standing, wearing, shapes);

  Ok(RowSurface {
    frame,
    lit,
    ink,
    quiet,
    words_x,
    moving,
  })
}

fn row_frame(bleeds: Bleeds, band: Band, card: &Card) -> Result<RowFrame, Never> {
  let (left, right, top, tall) = match bleeds {
    Bleeds::Yes => {
      let Ok(bounds) = card.bounds();
      (bounds.x0, bounds.x1, band.top, band.height)
    }
    Bleeds::No => {
      let Ok(left) = inside_left(card);
      let Ok(right) = inside_right(card);

      (
        left,
        right,
        band
          .top
          .within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
        band.height.within_limits_subtract(BETWEEN_ROWS),
      )
    }
  };
  let Ok(box_tall) = fitted::<i32, u32>(tall);
  let Ok(box_wide) = width(right.within_limits_subtract(left));
  Ok(RowFrame {
    top,
    tall,
    left,
    right,
    size: Size {
      width: box_wide,
      height: box_tall,
    },
  })
}

fn row_surface_bleeds(standing: Standing, looked: Option<&Path>) -> Result<Bleeds, Never> {
  Ok(match (standing.opened, looked) {
    (Opened::Expanded, Some(_)) => Bleeds::Yes,
    (Opened::Expanded, None) | (Opened::No, _) => Bleeds::No,
  })
}

fn row_surface_lit(
  standing: Standing,
) -> Result<(Lit, console_panel_user_interface_canvas::canvas::RowTone), Never> {
  let lit = match (standing.highlight, standing.beside) {
    (Highlight::Yes, Beside::No) => Lit::Row,
    (Highlight::Yes, Beside::Yes) => Lit::Beside,
    (Highlight::No, _) => Lit::No,
  };

  let tone = match lit {
    Lit::Row => crate::canvas::RowTone::Focused,
    Lit::Beside | Lit::No => crate::canvas::RowTone::Normal,
  };
  Ok((lit, tone))
}

fn row_surface_ground(
  wearing: &Wearing,
  heading: Heading,
  lit: Lit,
  row_colors: &console_panel_user_interface_canvas::canvas::RowColors,
) -> Result<Option<(Oklch, Edge)>, Never> {
  Ok(match (lit, heading) {
    (Lit::Row, _) => Some((row_colors.fill, Edge::None)),
    (Lit::Beside, _) => Some((
      row_colors.fill,
      Edge::Of {
        wide: CARD_EDGE,
        color: wearing.pink,
      },
    )),
    (Lit::No, Heading::No) => Some((row_colors.fill, Edge::None)),
    (Lit::No, Heading::Yes) => None,
  })
}

fn row_surface_for_ground(
  row: &Row,
  bleeds: Bleeds,
  ground: Option<(Oklch, Edge)>,
) -> Result<Option<(Oklch, Edge)>, Never> {
  Ok(match (bleeds, &row.buttons) {
    (Bleeds::No, None) => ground,
    (Bleeds::Yes, _) | (Bleeds::No, Some(_)) => None,
  })
}

fn row_surface_ink(
  heading: Heading,
  lit: Lit,
  row_colors: &console_panel_user_interface_canvas::canvas::RowColors,
  progress: Progress,
) -> Result<(Oklch, Oklch), Never> {
  Ok(match (lit, heading, progress) {
    (Lit::Row, _, _) => (row_colors.ink, row_colors.quiet),
    (Lit::Beside | Lit::No, Heading::Yes, _)
    | (Lit::Beside | Lit::No, Heading::No, Progress::Running) => {
      (row_colors.quiet, row_colors.quiet)
    }
    (Lit::Beside | Lit::No, Heading::No, Progress::Idle) => (row_colors.ink, row_colors.quiet),
  })
}

fn row_moving(
  (looked, bleeds): (Option<&Path>, Bleeds),
  frame: &RowFrame,
  standing: Standing,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<Option<Moving>, Never> {
  let left = frame.left;
  let top = frame.top;
  let Size {
    width: box_wide,
    height: box_tall,
  } = frame.size;
  let moving = match looked {
    Some(path) => {
      let Ok(edges) = row_moving_for_path(bleeds);
      let Ok(inset) = fitted::<u32, i32>(edges);
      let moving = Moving {
        of: path.to_path_buf(),
        inks: Inks {
          ground: wearing.night,
          words: wearing.text,
        },
        at: Point {
          x: left.within_limits_add(inset),
          y: top.within_limits_add(inset),
        },
        room: Size {
          width: box_wide.within_limits_subtract(edges.within_limits_multiply(2)),
          height: box_tall.within_limits_subtract(edges.within_limits_multiply(2)),
        },
      };
      let Ok(now) = crate::frames::snapshot(path, moving.room);

      match (now, standing.zoom.zoomed()) {
        (Some((pixels, caption)), Ok(crate::zoom::Zoomed::Whole)) => {
          let Ok(picture) = place_picture(&moving, pixels);
          let Ok(said) = said_over(&moving, &picture, &caption);

          shapes.push(Shape::Picture(picture));
          shapes.extend(said);
        }
        (Some((pixels, _caption)), Ok(crate::zoom::Zoomed::ZoomedIn)) => {
          let Ok(sharper) = sharper_room(moving.room, standing.zoom);
          let Ok(()) = crate::frames::sharpened(path, sharper);
          let Ok(picture) = zoomed_in(&moving, pixels, standing.zoom);

          shapes.push(Shape::Cropped(picture));
        }
        (None, _) => {}
      }

      Some(moving)
    }
    None => None,
  };

  Ok(moving)
}

fn row_moving_for_path(bleeds: Bleeds) -> Result<u32, Never> {
  Ok(match bleeds {
    Bleeds::Yes => 0,
    Bleeds::No => CARD_EDGE.within_limits_multiply(4),
  })
}

pub(super) struct RowText {
  pub(super) band: Band,
  pub(super) words_x: i32,
  pub(super) far: i32,
  pub(super) width: u32,
  pub(super) lit: Lit,
  pub(super) ink: Oklch,
  pub(super) quiet: Oklch,
}

struct RowDrawing<'a> {
  shapes: &'a mut Vec<Shape>,
  touching: &'a mut Vec<HitRegion>,
}

fn row_words(
  (row, measured_row_2): (&Row, &MeasuredRow),
  standing: Standing,
  text: RowText,
  wearing: &Wearing,
  drawing: RowDrawing<'_>,
) -> Result<(), Never> {
  let RowText {
    band: Band { top, height: tall },
    words_x,
    far: far_2,
    lit,
    ink,
    ..
  } = text;
  let line = Line {
    row: standing.at,
    top,
    height: tall,
    far: far_2,
    ink,
  };
  let Ok((said, pressed, far_3)) = row_controls(row, measured_row_2, line, &text, wearing);

  drawing.shapes.extend(said);
  drawing.touching.extend(pressed);

  let Ok(()) = bar_after_the_words(
    row,
    (&mut *drawing.shapes, &mut *drawing.touching),
    (Line { far: far_3, ..line }, words_x, lit),
    measured_row_2,
    wearing,
  );

  let Ok(cells_ink) = row_words_cells_ink(row, wearing, lit);
  let Ok(weight) = weight_of(row);
  let across_the_row = Span {
    from: words_x,
    to: far_3,
  };

  let Ok(cells) = cell_shapes(
    row,
    measured_row_2,
    text.band,
    across_the_row,
    Inked {
      ink: cells_ink,
      weight,
      wearing,
    },
  );

  drawing.shapes.extend(cells);

  row_title(
    drawing.shapes,
    &row.says,
    measured_row_2.says,
    weight,
    RowText { far: far_3, ..text },
  )
}

fn row_controls(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  text: &RowText,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let RowText {
    words_x,
    width: box_wide,
    quiet,
    lit,
    ..
  } = *text;
  let Ok(holds) = crate::page::holds(row);

  match holds {
    Holds::Level => level_shapes(row, measured_row, line, wearing),
    Holds::Control(Control::Switch(switch)) => switch_shapes(switch, line, wearing),
    Holds::Control(Control::Slider(slider)) => {
      slider_shapes(slider, (row, measured_row), (line, words_x), (lit, wearing))
    }
    Holds::Choices => picker_shapes(row, measured_row, (line, words_x), wearing),
    Holds::None => {
      let Ok(available) = width(line.far.within_limits_subtract(words_x));
      let wide = box_wide.within_limits_divide(2).min(available);

      aside_shapes(row, measured_row, Line { ink: quiet, ..line }, wide)
    }
  }
}

fn row_title(
  shapes: &mut Vec<Shape>,
  title: &str,
  natural: Size<u32>,
  weight: Weight,
  text: RowText,
) -> Result<(), Never> {
  let Ok(available) = width(text.far.within_limits_subtract(text.words_x));
  let Ok(face) = font(TextStyle::Body);
  let run = Run {
    said: title,
    weight,
    width: available,
  };
  let Ok(label) = row_label(run, natural, &face);
  let (said, measured) = match label {
    Some(visible) => visible,
    None => return Ok(()),
  };
  let Ok(down) = middle(text.band, measured);

  shapes.push(Shape::Text(Text {
    at: Point {
      x: text.words_x,
      y: down,
    },
    width: available,
    said,
    weight,
    font: face,
    ink: text.ink,
  }));

  Ok(())
}

fn row_words_cells_ink(row: &Row, wearing: &Wearing, lit: Lit) -> Result<Oklch, Never> {
  Ok(match (lit, row.naming) {
    (Lit::Row, _) => wearing.night,
    (Lit::Beside | Lit::No, true) => wearing.soft,
    (Lit::Beside | Lit::No, false) => wearing.text,
  })
}

fn bar_after_the_words(
  row: &Row,
  (shapes, touching): (&mut Vec<Shape>, &mut Vec<HitRegion>),
  (line, words_x, lit): (Line, i32, Lit),
  measured_row: &MeasuredRow,
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(worn) = console_core_controls::Inks::worn(wearing);
  let (set, knob) = match lit {
    Lit::Row => (wearing.night, wearing.night),
    Lit::Beside | Lit::No => (wearing.pink, wearing.text),
  };
  let inks = console_core_controls::Inks {
    track: wearing.soft,
    set,
    knob,
    ..worn
  };
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let mut track = Span {
    from: words_x
      .within_limits_add(says_wide)
      .within_limits_add(strip::GAP.within_limits_multiply(3)),
    to: line.far,
  };
  let Ok(bars) = bars(row);
  let Ok(holds) = crate::page::holds(row);
  let Ok((less, _more)) = crate::page::ends_of(row);

  match (bars, holds, less.is_empty()) {
    (Bars::Yes, Holds::Level, false) => {
      let less_2 = Nudge {
        said: less,
        measured: measured_row.less,
        step: -1,
      };
      let Ok(()) = nudge_shapes(
        (&mut *shapes, &mut *touching),
        less_2,
        (line, track.from),
        wearing,
      );

      track.from = track
        .from
        .within_limits_add(FINGER)
        .within_limits_add(strip::GAP.within_limits_multiply(2));
    }
    (Bars::Yes, Holds::Level, true)
    | (Bars::Yes, Holds::Control(_) | Holds::Choices | Holds::None, _)
    | (Bars::No, _, _) => {}
  }

  let Ok((drawn, reached)) = bar_shapes(row, (line, inks), track);

  shapes.extend(drawn);
  touching.extend(reached);

  Ok(())
}

fn selected_mark(
  shapes: &mut Vec<Shape>,
  selected: Selected,
  band: Band,
  (far, lit): (i32, Lit),
  wearing: &Wearing,
) -> Result<i32, Never> {
  match selected {
    Selected::No => return Ok(far),
    Selected::Yes => {}
  }

  let Ok(side) = fitted::<i32, u32>(SELECTED_MARK);
  let mark = Shape::Panel(console_core_shapes::Panel {
    at: Point {
      x: far.within_limits_subtract(SELECTED_MARK),
      y: band.top.within_limits_add(
        band
          .height
          .within_limits_subtract(SELECTED_MARK)
          .within_limits_divide(2),
      ),
    },
    size: Size {
      width: side,
      height: side,
    },
    round: Round(side.within_limits_divide(2)),
    fill: match lit {
      Lit::Row => wearing.night,
      Lit::Beside | Lit::No => wearing.pink,
    },
    edge: Edge::None,
  });

  shapes.push(mark);

  Ok(
    far
      .within_limits_subtract(SELECTED_MARK)
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  )
}

fn named_shapes(
  picture: &Picture,
  band: Band,
  left: i32,
  lit: Lit,
  wearing: &Wearing,
) -> Result<Option<Shape>, Never> {
  let icon = match picture {
    Picture::Named(icon) => *icon,
    Picture::None
    | Picture::Space
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_)
    | Picture::Bar(_) => return Ok(None),
  };
  let Ok(square) = fitted::<i32, u32>(strip::PICTURE);
  let within = console_core_shapes::Panel {
    at: Point {
      x: left
        .within_limits_add(INSIDE_A_ROW)
        .within_limits_subtract(strip::GAP),
      y: band.top.within_limits_add(
        band
          .height
          .within_limits_subtract(strip::PICTURE)
          .within_limits_divide(2),
      ),
    },
    size: Size {
      width: square,
      height: square,
    },
    round: Round(0),
    fill: wearing.ground,
    edge: Edge::None,
  };
  let Ok(glyph) = icon.glyph();
  let Ok(face) = glyphs();
  let Ok(measured) = measured_in(glyph, Weight::Plain, &face);
  let ink = match lit {
    Lit::Row => wearing.night,
    Lit::Beside | Lit::No => wearing.pink,
  };
  let Ok(drawn) = strip::centred((glyph, measured), &within, Weight::Plain, face, ink);

  Ok(Some(Shape::Text(drawn)))
}

pub(super) fn render_row(
  row: &Row,
  (band, card): (Band, &Card),
  standing: Standing,
  measured: &Measured<'_>,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  match &row.headline {
    Some(headline) => match headline.alignment {
      crate::page::Alignment::Leading => headline_shapes(headline, row, band, card, wearing),
      crate::page::Alignment::Trailing => trailing_headline_shapes(headline, band, card, wearing),
    },
    None => row_shapes(row, (band, card), standing, measured, wearing),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bleeds {
  Yes,
  No,
}

fn aside_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  available: u32,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  match row.aside.len() {
    0 => return Ok((Vec::new(), Vec::new(), line.far)),
    1.. => {}
  }

  let Ok(face_callout) = font(TextStyle::Callout);
  let run = Run {
    said: &row.aside,
    weight: Weight::Plain,
    width: available,
  };
  let Ok(label) = row_label(run, measured_row.aside, &face_callout);
  let (said, measured) = match label {
    Some(visible) => visible,
    None => return Ok((Vec::new(), Vec::new(), line.far)),
  };
  let Ok(wide_i) = fitted::<u32, i32>(measured.width);
  let Ok(down) = middle(
    Band {
      top: line.top,
      height: line.height,
    },
    measured,
  );

  let text = Shape::Text(Text {
    at: Point {
      x: line.far.within_limits_subtract(wide_i),
      y: down,
    },
    width: measured.width.within_limits_add(2),
    said,
    weight: Weight::Plain,
    font: face_callout,
    ink: line.ink,
  });

  Ok((
    vec![text],
    Vec::new(),
    line
      .far
      .within_limits_subtract(wide_i)
      .within_limits_subtract(strip::GAP.within_limits_multiply(4)),
  ))
}
