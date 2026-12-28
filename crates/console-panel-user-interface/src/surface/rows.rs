//! Measure wrapped labels and space between groups once for drawing, focus,
//! scrolling and hit testing.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use std::ops::Range;

use crate::fitting;
use crate::page::{Row, Wears};
use crate::row_window::{RowViewport, visible_rows};
use crate::strip;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_draw_painting::measure_text;

use super::{
  BETWEEN_ROWS, Band, Card, FINGER, INSIDE_A_ROW, MeasuredMarks, Point, RowText, Run,
  SELECTED_MARK, Shape, Text, TextStyle, Weight, beside_the_words, font, inside_left,
  inside_right, width,
};

pub(super) enum LayoutCache {
  Unmeasured,
  Measured { width: i32, layout: RowLayout },
}

impl LayoutCache {
  pub(super) fn layout(&self) -> Result<&RowLayout, Never> {
    Ok(match self {
      Self::Unmeasured => &RowLayout::Uniform,
      Self::Measured { layout, .. } => layout,
    })
  }

  pub(super) fn measure(
    &mut self,
    rows: &[Row],
    card: &Card,
    marks: MeasuredMarks,
  ) -> Result<(), Never> {
    match self {
      Self::Measured { width, .. } => match (*width).cmp(&card.width) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      },
      Self::Unmeasured => {}
    }

    let Ok(layout) = RowLayout::measure(rows, card, marks);
    *self = Self::Measured {
      width: card.width,
      layout,
    };

    Ok(())
  }
}

pub(super) enum RowLayout {
  Uniform,
  Wrapped(Vec<WrappedRow>),
}

pub(super) struct WrappedRow {
  band: Band,
  stacked: Option<StackedText>,
}

impl RowLayout {
  pub(super) fn measure(rows: &[Row], card: &Card, marks: MeasuredMarks) -> Result<Self, Never> {
    match rows
      .iter()
      .all(|row| (row.stacked, row.space_above) == (false, false))
      .then_some(Self::Uniform)
    {
      Some(layout) => return Ok(layout),
      None => {}
    }

    Self::measure_inside_left(rows, card, marks)
  }

  fn measure_inside_left(rows: &[Row], card: &Card, marks: MeasuredMarks) -> Result<Self, Never> {
    let Ok(left) = inside_left(card);
    let Ok(right) = inside_right(card);
    let mut top = 0i32;
    let mut measured = Vec::with_capacity(rows.len());

    for row in rows {
      match row
        .space_above
        .then_some(strip::GAP.within_limits_multiply(2))
      {
        Some(gap) => top = top.within_limits_add(gap),
        None => {}
      }

      let stacked = row.stacked.then(|| {
        let Ok(wide) = label_width(row, right.within_limits_subtract(left), marks);
        let Ok(text) = StackedText::measure(row, wide);
        text
      });
      let height = match stacked {
        Some(text) => text
          .height
          .within_limits_add(strip::GAP.within_limits_multiply(2))
          .within_limits_add(BETWEEN_ROWS)
          .max(fitting::ROW),
        None => fitting::ROW,
      };
      measured.push(WrappedRow {
        band: Band { top, height },
        stacked,
      });
      top = top.within_limits_add(height);
    }

    Ok(Self::Wrapped(measured))
  }

  pub(super) fn row(&self, at: u64) -> Result<(Band, Option<StackedText>), Never> {
    match self {
      Self::Uniform => {}
      Self::Wrapped(rows) => {
        let Ok(slot) = index(at);

        match rows.get(slot) {
          Some(row) => return Ok((row.band, row.stacked)),
          None => {}
        }
      }
    }

    let Ok(position) = fitted::<u64, i32>(at);
    Ok((
      Band {
        top: position.within_limits_multiply(fitting::ROW),
        height: fitting::ROW,
      },
      None,
    ))
  }

  pub(super) fn height(&self, count: u64) -> Result<i32, Never> {
    Ok(match self {
      Self::Uniform => {
        let Ok(many) = fitted::<u64, i32>(count);
        many.within_limits_multiply(fitting::ROW)
      }
      Self::Wrapped(rows) => match rows.last() {
        Some(row) => row.band.top.within_limits_add(row.band.height),
        None => 0,
      },
    })
  }

  pub(super) fn visible(&self, viewport: RowViewport) -> Result<Range<u64>, Never> {
    let rows = match self {
      Self::Uniform => return visible_rows(viewport),
      Self::Wrapped(rows) => rows,
    };

    match viewport.height {
      ..=0 => return Ok(0..0),
      1.. => {}
    }

    let bottom = |row: &WrappedRow| {
      row
        .band
        .top
        .within_limits_add(row.band.height)
        .within_limits_add(viewport.stage)
    };
    let end = viewport.scroll.within_limits_add(viewport.height);
    let Ok(first) = fitted::<_, u64>(rows.partition_point(|row| bottom(row) <= viewport.scroll));
    let Ok(last) = fitted::<_, u64>(rows.partition_point(|row| bottom(row) < end));
    let Ok(count) = fitted::<_, u64>(rows.len());

    Ok(first..last.within_limits_add(1).min(count))
  }
}

fn label_width(row: &Row, inside: i32, marks: MeasuredMarks) -> Result<u32, Never> {
  let Ok(picture) = beside_the_words(&row.picture);
  let Ok(wears) = crate::page::wears(row);
  let end = match wears {
    Wears::WhatElse => FINGER.within_limits_add(strip::GAP.within_limits_multiply(3)),
    Wears::None => INSIDE_A_ROW,
  };
  let arrow = match row.opens.then_some(marks.into.width) {
    Some(mark_width) => {
      let Ok(into) = fitted::<u32, i32>(mark_width);
      into.within_limits_add(strip::GAP.within_limits_multiply(3))
    }
    None => 0,
  };
  let selected = row.key.as_ref().map_or(0, |_| {
    SELECTED_MARK.within_limits_add(strip::GAP.within_limits_multiply(3))
  });

  width(
    inside
      .within_limits_subtract(INSIDE_A_ROW)
      .within_limits_subtract(picture)
      .within_limits_subtract(end)
      .within_limits_subtract(arrow)
      .within_limits_subtract(selected)
      .max(1),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StackedText {
  width: u32,
  height: i32,
  detail_at: i32,
}

impl StackedText {
  fn measure(row: &Row, width: u32) -> Result<Self, Never> {
    let Ok(body) = font(TextStyle::Body);
    let Ok(title) = measure_text(
      Run {
        said: &row.says,
        weight: Weight::Bold,
        width,
      },
      &body,
    );
    let Ok(title_height) = fitted::<u32, i32>(title.height);
    let detail_at = title_height.within_limits_add(strip::GAP);
    let height = match row.aside.as_str() {
      "" => title_height,
      aside => {
        let Ok(callout) = font(TextStyle::Callout);
        let Ok(detail) = measure_text(
          Run {
            said: aside,
            weight: Weight::Plain,
            width,
          },
          &callout,
        );
        let Ok(detail_height) = fitted::<u32, i32>(detail.height);
        detail_at.within_limits_add(detail_height)
      }
    };

    Ok(Self {
      width,
      height,
      detail_at,
    })
  }

  pub(super) fn draw(
    self,
    row: &Row,
    text: RowText,
    shapes: &mut Vec<Shape>,
  ) -> Result<(), Never> {
    let top = text.band.top.within_limits_add(
      text
        .band
        .height
        .within_limits_subtract(self.height)
        .within_limits_divide(2),
    );
    let Ok(body) = font(TextStyle::Body);
    shapes.push(Shape::Text(Text {
      at: Point {
        x: text.words_x,
        y: top,
      },
      width: self.width,
      said: row.says.clone(),
      weight: Weight::Bold,
      font: body,
      ink: text.ink,
    }));

    match row.aside.as_str() {
      "" => {}
      aside => {
        let Ok(callout) = font(TextStyle::Callout);
        shapes.push(Shape::Text(Text {
          at: Point {
            x: text.words_x,
            y: top.within_limits_add(self.detail_at),
          },
          width: self.width,
          said: aside.to_owned(),
          weight: Weight::Plain,
          font: callout,
          ink: text.quiet,
        }));
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::page::Aside;
  use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};

  #[test]
  fn space_between_rows_is_outside_the_following_row() {
    let Ok(recording) = Row::text("Recording", Aside(""));
    let Ok(search) = Row::text("Search", Aside(""));
    let Ok(separated) = search.with_space_above();
    let card = Card {
      x: 0,
      y: 0,
      width: 640,
      height: 360,
    };
    let Ok(marks) = super::super::measure_marks();
    let Ok(layout) = RowLayout::measure(&[recording, separated], &card, marks);
    let Ok((first, _)) = layout.row(0);
    let Ok((second, _)) = layout.row(1);

    assert_eq!(first.top, 0);
    assert_eq!(second.height, first.height);
    assert_eq!(
      second.top.within_limits_subtract(first.height),
      strip::GAP.within_limits_multiply(2)
    );
  }
}
