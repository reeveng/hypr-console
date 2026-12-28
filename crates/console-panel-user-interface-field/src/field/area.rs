//! Painting and pointer placement for a multiline editor with caller-supplied rows.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use std::ops::Range;

use console_core_color::Oklch;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Font, Panel, Round, Shape, Text, Weight};
use console_draw_painting::{Run, measure_text};
use console_input_text::{Row, TextArea, between};

pub struct Line {
  pub row: Row,
  pub at: Point<i32>,
  pub size: Size<u32>,
  pub font: Font,
  pub weight: Weight,
}

#[derive(Clone, Copy)]
pub struct Colors {
  pub text: Oklch,
  pub background: Oklch,
  pub caret: Oklch,
  pub placeholder: Oklch,
}

pub struct View<'a> {
  pub area: &'a TextArea,
  pub lines: &'a [Line],
  pub hint: &'a str,
}

#[derive(Clone, Copy)]
pub enum Focus {
  Editing,
  Reading,
}

impl View<'_> {
  pub fn caret_at(&self, at: Point<i32>) -> Result<u32, Never> {
    let nearest = self.lines.iter().min_by_key(|line| {
      let Ok(half) = fitted::<u32, i32>(line.size.height.within_limits_divide(2));
      line.at.y.within_limits_add(half).abs_diff(at.y)
    });
    let line = match nearest {
      Some(line) => line,
      None => return self.area.caret(),
    };
    let Ok(text) = self.area.text();
    let Ok(said) = between(text, line.row.start..line.row.end);
    let Ok(local) = caret_position(
      said,
      &line.font,
      line.weight,
      at.x.within_limits_subtract(line.at.x).max(0).unsigned_abs(),
    );

    Ok(line.row.start.within_limits_add(local))
  }

  pub fn paint(
    &self,
    shapes: &mut Vec<Shape>,
    colors: Colors,
    focus: Focus,
  ) -> Result<(), Never> {
    let Ok(text) = self.area.text();
    let Ok(caret) = self.area.caret();
    let Ok((selection, caret_row)) = self.paint_selection(focus, caret);
    let Ok(fill) = colors
      .background
      .at(colors.background.lightness * 0.8 + colors.text.lightness * 0.2);

    for line in self.lines {
      let Ok(line_text) = between(text, line.row.start..line.row.end);
      let (said, ink) = match (text.is_empty(), line.row.start) {
        (true, 0) => (self.hint, colors.placeholder),
        _ => (line_text, colors.text),
      };
      let Ok(()) = line.highlight(shapes, text, selection.as_ref(), fill);
      shapes.push(Shape::Text(Text {
        at: line.at,
        width: line.size.width,
        said: said.to_owned(),
        weight: line.weight,
        font: line.font.clone(),
        ink,
      }));

      let active = caret_row.is_some_and(|row| std::ptr::eq(row, line));

      match Equality::from(active) {
        Equality::Equal => {
          let Ok(offset) = line.offset(text, caret);
          let Ok(()) = line.marker(shapes, offset..offset.within_limits_add(2), colors.caret);
        }
        Equality::Unequal => {}
      }
    }

    Ok(())
  }

  fn paint_selection(
    &self,
    focus: Focus,
    caret: u32,
  ) -> Result<(Option<Range<u32>>, Option<&Line>), Never> {
    Ok(match focus {
      Focus::Editing => {
        let Ok(selection) = self.area.selection();
        let caret_row = self
          .lines
          .iter()
          .rev()
          .find(|line| (line.row.start..=line.row.end).contains(&caret));
        (selection, caret_row)
      }
      Focus::Reading => (None, None),
    })
  }
}

impl Line {
  fn offset(&self, text: &str, position: u32) -> Result<u32, Never> {
    let Ok(before) = between(text, self.row.start..position);
    advance(before, &self.font, self.weight)
  }

  fn highlight(
    &self,
    shapes: &mut Vec<Shape>,
    text: &str,
    selection: Option<&Range<u32>>,
    fill: Oklch,
  ) -> Result<(), Never> {
    let range = match selection {
      Some(range) => range,
      None => return Ok(()),
    };
    let start = range.start.max(self.row.start);
    let end = range.end.min(self.row.end);

    match ::core::cmp::PartialOrd::partial_cmp(&(start), &(end)) {
      Some(::core::cmp::Ordering::Less) => {
        let Ok(from) = self.offset(text, start);
        let Ok(to) = self.offset(text, end);
        self.marker(shapes, from..to, fill)
      }
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Ok(()),
    }
  }

  fn marker(
    &self,
    shapes: &mut Vec<Shape>,
    pixels: Range<u32>,
    fill: Oklch,
  ) -> Result<(), Never> {
    let Ok(offset) = fitted::<u32, i32>(pixels.start);
    shapes.push(Shape::Panel(Panel {
      at: Point {
        x: self.at.x.within_limits_add(offset),
        ..self.at
      },
      size: Size {
        width: pixels.end.within_limits_subtract(pixels.start),
        height: self.size.height,
      },
      round: Round(0),
      fill,
      edge: Edge::None,
    }));
    Ok(())
  }
}

pub fn caret_position(said: &str, font: &Font, weight: Weight, x: u32) -> Result<u32, Never> {
  let Ok(letters) = console_input_text::grapheme_count(said);
  let mut previous = 0_u32;

  for caret in 1..=letters {
    let Ok(prefix) = between(said, 0..caret);
    let Ok(right) = advance(prefix, font, weight);
    let middle = previous.within_limits_add(right.within_limits_subtract(previous).div_ceil(2));

    match ::core::cmp::PartialOrd::partial_cmp(&(x), &(middle)) {
      Some(::core::cmp::Ordering::Less) => return Ok(caret.within_limits_subtract(1)),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        previous = right
      }
    }
  }

  Ok(letters)
}

fn advance(said: &str, font: &Font, weight: Weight) -> Result<u32, Never> {
  let Ok(measured) = measure_text(
    Run {
      said,
      weight,
      width: u32::MAX,
    },
    font,
  );
  Ok(measured.width)
}
