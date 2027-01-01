//! Place cells, progress bars, switches, sliders and choices.

use super::Span;
use super::buttons::{Button, button};
use super::labels::{measured_in, text_shape};
use super::measurement::MeasuredRow;
use super::row::{LEVEL_SAID, Line, Lit};
use super::{
  Band, CONTROL_TALL, FINGER, Highlight, HitRegion, Lands, NO_ROOM, PICKER_MOST, SLIDER_MOST,
  font, glyphs, middle, width,
};
use crate::page::{Choices, Picture, Row};
use crate::strip;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::Oklch;
use console_core_color::palette::Wearing;
use console_core_controls::{Choice, Lettering, Picker, Slider, Switch};
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Round, Shape, Text, Weight};

pub(super) fn bar_shapes(
  row: &Row,
  (line, inks): (Line, console_core_controls::Inks),
  track: Span,
) -> Result<(Vec<Shape>, Vec<HitRegion>), Never> {
  let bar = match &row.picture {
    Picture::Bar(bar) => *bar,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_) => return Ok((Vec::new(), Vec::new())),
  };

  let wide = track.to.within_limits_subtract(track.from);

  match wide {
    ..=0 => return Ok((Vec::new(), Vec::new())),
    1.. => {}
  }

  let Ok(slider) = bar.slider();
  let Ok(frame) = control_frame(
    Line {
      far: track.to,
      ..line
    },
    wide,
  );
  let Ok(shapes) = slider.shapes(frame, inks);

  let seek = row.seek.as_ref().map(|_| Lands::Seek {
    row: line.row,
    frame,
  });
  let Ok(touching) = seek_regions(seek, line, (track.from, wide), inks.track);
  Ok((shapes, touching))
}

fn seek_regions(
  seek: Option<Lands>,
  line: Line,
  (left, wide): (i32, i32),
  fill: Oklch,
) -> Result<Vec<HitRegion>, Never> {
  Ok(match seek {
    Some(lands) => {
      let Ok(tall) = width(line.height);
      let Ok(across) = width(wide);

      vec![HitRegion {
        lands,
        panel: console_core_shapes::Panel {
          at: Point {
            x: left,
            y: line.top,
          },
          size: Size {
            width: across,
            height: tall,
          },
          round: Round(0),
          fill,
          edge: Edge::None,
        },
      }]
    }
    None => Vec::new(),
  })
}

pub(super) struct Inked<'a> {
  pub(super) ink: Oklch,
  pub(super) weight: Weight,
  pub(super) wearing: &'a Wearing,
}

pub(super) fn cell_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  band: Band,
  span: Span,
  inked: Inked<'_>,
) -> Result<Vec<Shape>, Never> {
  let mut shapes = Vec::new();
  let Ok(many) = fitted::<_, i32>(row.cells.len());
  let each = match many {
    0 => return Ok(shapes),
    many_2 => span
      .to
      .within_limits_subtract(span.from)
      .within_limits_divide(many_2),
  };
  let Ok(wide) = width(each);
  let Ok(tall) = width(band.height);
  let Ok(face) = font(TextStyle::Body);
  let lit_wide = wide.min(tall);
  let Ok(lit_wide_i) = fitted::<u32, i32>(lit_wide);

  for (at, cell) in row.cells.iter().enumerate() {
    let Ok(step) = fitted::<_, i32>(at);
    let from = span
      .from
      .within_limits_add(step.within_limits_multiply(each));
    let said = measured_row.cells.get(at).map_or(NO_ROOM, |said| *said);

    match cell.icon {
      Some(icon) => {
        let Ok(glyph) = icon.glyph();
        let Ok(glyph_face) = glyphs();
        let Ok(glyph_said) = measured_in(glyph, Weight::Plain, &glyph_face);
        let Ok(glyph_wide) = fitted::<u32, i32>(glyph_face.height);
        let Ok(said_wide) = fitted::<u32, i32>(said.width);
        let gap = strip::GAP.within_limits_multiply(2);
        let whole = glyph_wide
          .within_limits_add(gap)
          .within_limits_add(said_wide);
        let start = from.within_limits_add(
          each
            .within_limits_subtract(whole)
            .max(0)
            .within_limits_divide(2),
        );
        let Ok(glyph_down) = middle(band, glyph_said);
        let Ok(said_down) = middle(band, said);
        let Ok((drawn_glyph, _)) = text_shape(
          glyph,
          Point {
            x: start,
            y: glyph_down,
          },
          Weight::Plain,
          glyph_face,
          inked.wearing.pink,
        );
        let Ok((drawn_said, _)) = text_shape(
          &cell.says,
          Point {
            x: start.within_limits_add(glyph_wide).within_limits_add(gap),
            y: said_down,
          },
          inked.weight,
          face.clone(),
          inked.ink,
        );

        shapes.push(drawn_glyph);
        shapes.push(drawn_said);

        continue;
      }
      None => {}
    }

    let within = console_core_shapes::Panel {
      at: Point {
        x: from.within_limits_add(
          each
            .within_limits_subtract(lit_wide_i)
            .within_limits_divide(2),
        ),
        y: band.top,
      },
      size: Size {
        width: lit_wide,
        height: tall,
      },
      round: Round(lit_wide.within_limits_divide(2)),
      fill: inked.wearing.pink,
      edge: Edge::None,
    };
    let Ok(ink) = cell_background(&mut shapes, within, cell.now, &inked);
    let Ok(words) = strip::centred((&cell.says, said), &within, inked.weight, face.clone(), ink);

    shapes.push(Shape::Text(words));
  }

  Ok(shapes)
}

fn cell_background(
  shapes: &mut Vec<Shape>,
  within: console_core_shapes::Panel,
  now: crate::page::Active,
  inked: &Inked<'_>,
) -> Result<Oklch, Never> {
  Ok(match now {
    crate::page::Active::Yes => {
      shapes.push(Shape::Panel(within));
      inked.wearing.night
    }
    crate::page::Active::No => inked.ink,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Bars {
  Yes,
  No,
}

pub(super) fn bars(row: &Row) -> Result<Bars, Never> {
  Ok(match &row.picture {
    Picture::Bar(_) => Bars::Yes,
    Picture::None
    | Picture::Space
    | Picture::Named(_)
    | Picture::At(_)
    | Picture::Sleeve(_)
    | Picture::Showing(_)
    | Picture::Playing(_)
    | Picture::Written(_) => Bars::No,
  })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Nudge<'a> {
  pub(super) said: &'a str,
  pub(super) measured: Size<u32>,
  pub(super) step: i32,
}

pub(super) fn nudge_shapes(
  (shapes, touching): (&mut Vec<Shape>, &mut Vec<HitRegion>),
  nudge: Nudge<'_>,
  (line, x): (Line, i32),
  wearing: &Wearing,
) -> Result<(), Never> {
  let Ok(tall) = fitted::<i32, u32>(line.height);
  let (drawn, reached) = button(
    Button {
      at: Point { x, y: line.top },
      size: Size {
        width: FINGER.unsigned_abs(),
        height: tall,
      },
      said: nudge.said,
      measured: nudge.measured,
      lands: Lands::Nudge {
        row: line.row,
        step: nudge.step,
      },
      stood: Highlight::No,
    },
    wearing,
  )?;

  shapes.extend(drawn);
  touching.push(reached);

  Ok(())
}

fn level_said_shapes(
  shapes: &mut Vec<Shape>,
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
) -> Result<i32, Never> {
  match row.aside.len() {
    0 => return Ok(line.far),
    1.. => {}
  }

  let Ok(aside_wide) = fitted::<u32, i32>(measured_row.aside.width);
  let Ok(kept) = fitted::<u32, i32>(measured_row.aside.width.max(LEVEL_SAID));
  let Ok(down) = middle(
    Band {
      top: line.top,
      height: line.height,
    },
    measured_row.aside,
  );

  let Ok(face_callout) = font(TextStyle::Callout);

  shapes.push(Shape::Text(Text {
    at: Point {
      x: line.far.within_limits_subtract(aside_wide),
      y: down,
    },
    width: measured_row.aside.width.within_limits_add(2),
    said: row.aside.clone(),
    weight: Weight::Plain,
    font: face_callout,
    ink: line.ink,
  }));

  Ok(
    line
      .far
      .within_limits_subtract(kept)
      .within_limits_subtract(strip::GAP.within_limits_multiply(2)),
  )
}

pub(super) fn level_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  line: Line,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let mut shapes = Vec::new();
  let mut touching = Vec::new();
  let Ok((less, more)) = crate::page::ends_of(row);
  let Ok(bars) = bars(row);
  let Ok(right) = match bars {
    Bars::Yes => level_said_shapes(&mut shapes, row, measured_row, line),
    Bars::No => Ok(line.far),
  };
  let increase = Nudge {
    said: more,
    measured: measured_row.more,
    step: 1,
  };
  let Ok(after_more) = increase.draw(
    (&mut shapes, &mut touching),
    Line { far: right, ..line },
    wearing,
  );

  match bars {
    Bars::Yes => Ok((shapes, touching, after_more)),
    Bars::No => {
      let Ok(before) = level_said_shapes(
        &mut shapes,
        row,
        measured_row,
        Line {
          far: after_more,
          ..line
        },
      );
      let decrease = Nudge {
        said: less,
        measured: measured_row.less,
        step: -1,
      };
      let Ok(far) = decrease.draw(
        (&mut shapes, &mut touching),
        Line {
          far: before,
          ..line
        },
        wearing,
      );
      Ok((shapes, touching, far))
    }
  }
}

impl Nudge<'_> {
  fn draw(
    self,
    output: (&mut Vec<Shape>, &mut Vec<HitRegion>),
    line: Line,
    wearing: &Wearing,
  ) -> Result<i32, Never> {
    match self.said {
      "" => return Ok(line.far),
      _ => {}
    }

    let left = line.far.within_limits_subtract(FINGER);
    let Ok(()) = nudge_shapes(output, self, (line, left), wearing);
    let gaps = match self.step {
      ..=0 => 3,
      1.. => 2,
    };
    Ok(left.within_limits_subtract(strip::GAP.within_limits_multiply(gaps)))
  }
}

fn control_frame(line: Line, wide: i32) -> Result<Rectangle<i32>, Never> {
  let top = line.top.within_limits_add(
    line
      .height
      .within_limits_subtract(CONTROL_TALL)
      .within_limits_divide(2),
  );

  Ok(Rectangle {
    origin: Point {
      x: line.far.within_limits_subtract(wide),
      y: top,
    },
    size: Size {
      width: wide,
      height: CONTROL_TALL,
    },
  })
}

pub(super) fn switch_shapes(
  switch: Switch,
  line: Line,
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let Ok(tall) = width(CONTROL_TALL);
  let Ok(sized) = Switch::sized(tall);
  let Ok(wide) = fitted::<u32, i32>(sized.width);
  let Ok(frame) = control_frame(line, wide);
  let Ok(inks) = console_core_controls::Inks::worn(wearing);
  let Ok(shapes) = switch.shapes(frame, inks);

  Ok((
    shapes,
    Vec::new(),
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(4)),
  ))
}

pub(super) fn slider_shapes(
  slider: Slider,
  (row, measured_row): (&Row, &MeasuredRow),
  (line, words_x): (Line, i32),
  (lit, wearing): (Lit, &Wearing),
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let mut shapes = Vec::new();
  let Ok(far) = level_said_shapes(&mut shapes, row, measured_row, line);
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let from = words_x
    .within_limits_add(says_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let wide = far.within_limits_subtract(from).clamp(0, SLIDER_MOST);
  let Ok(frame) = control_frame(Line { far, ..line }, wide);
  let Ok(worn) = console_core_controls::Inks::worn(wearing);

  let inks = match lit {
    Lit::Row => console_core_controls::Inks {
      knob: wearing.night,
      ..worn
    },
    Lit::Beside | Lit::No => worn,
  };

  let Ok(drawn) = slider.shapes(frame, inks);
  let Ok(across) = width(wide);
  let Ok(tall) = width(line.height);
  let reached = HitRegion {
    lands: Lands::Slider {
      row: line.row,
      frame,
    },
    panel: console_core_shapes::Panel {
      at: Point {
        x: frame.origin.x,
        y: line.top,
      },
      size: Size {
        width: across,
        height: tall,
      },
      round: Round(0),
      fill: wearing.panel,
      edge: Edge::None,
    },
  };

  shapes.extend(drawn);

  Ok((
    shapes,
    vec![reached],
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  ))
}

pub(super) fn choices_of(choices: &Choices) -> Result<Vec<Choice<'_>>, Never> {
  let Ok(face) = font(TextStyle::Body);

  Ok(
    choices
      .said
      .iter()
      .map(|said| {
        let Ok(measured) = measured_in(said, Weight::Plain, &face);

        Choice {
          said,
          wide: measured.width,
        }
      })
      .collect(),
  )
}

fn picker_frame(picker: &Picker<'_>, (line, from): (Line, i32)) -> Result<Rectangle<i32>, Never> {
  let Ok(tall) = width(CONTROL_TALL);
  let Ok(wanted) = picker.segmented_wide(tall);
  let Ok(wanted_2) = fitted::<u32, i32>(wanted);
  let room = line.far.within_limits_subtract(from).max(0);

  let wide = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(wanted_2),
    &::core::convert::identity(room),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => wanted_2,
    ::core::cmp::Ordering::Greater => room.min(PICKER_MOST),
  };

  control_frame(line, wide)
}

pub(super) fn picker_shapes(
  row: &Row,
  measured_row: &MeasuredRow,
  (line, words_x): (Line, i32),
  wearing: &Wearing,
) -> Result<(Vec<Shape>, Vec<HitRegion>, i32), Never> {
  let choices = match &row.choices {
    Some(choices) => choices,
    None => return Ok((Vec::new(), Vec::new(), line.far)),
  };

  let Ok(measured) = choices_of(choices);
  let picker = Picker {
    choices: &measured,
    chosen: choices.chosen,
  };
  let Ok(says_wide) = fitted::<u32, i32>(measured_row.says.width);
  let from = words_x
    .within_limits_add(says_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let Ok(frame) = picker_frame(&picker, (line, from));
  let Ok(face) = font(TextStyle::Body);
  let lettering = Lettering {
    font: face,
    weight: Weight::Plain,
    tall: measured_row.says.height,
  };
  let Ok(inks) = console_core_controls::Inks::worn(wearing);
  let Ok(shapes) = picker.shapes(frame, inks, &lettering);
  let Ok(across) = width(frame.size.width);
  let Ok(tall) = width(line.height);
  let reached = HitRegion {
    lands: Lands::Picker {
      row: line.row,
      frame,
    },
    panel: console_core_shapes::Panel {
      at: Point {
        x: frame.origin.x,
        y: line.top,
      },
      size: Size {
        width: across,
        height: tall,
      },
      round: Round(0),
      fill: wearing.panel,
      edge: Edge::None,
    },
  };

  Ok((
    shapes,
    vec![reached],
    frame
      .origin
      .x
      .within_limits_subtract(strip::GAP.within_limits_multiply(3)),
  ))
}
