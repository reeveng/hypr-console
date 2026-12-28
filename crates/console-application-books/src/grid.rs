//! Where each cover goes in the library, and where a press of the d-pad lands.
//!
//! The covers stand side by side at the proportions of a book, two wide to
//! three tall, as many to a row as the screen holds at a width a thumb can
//! land on, and the rows run down under a line holding the name and the search.
//! How many fit is worked out from the room rather than written down, so the
//! same library is right at every size the desktop is set to.
//!
//! The d-pad walks the covers the way the eye reads them: left and right along
//! a row and on to the next one at the end of it, up and down a column. The
//! library scrolls a row at a time so the selected cover is always all
//! there, which is the only promise a scrolled grid has to keep.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_geometry::{Point, Size};
use std::num::NonZeroU32;

use console_core_never::Never;
use console_core_number_conversion::fitted;

use console_panel_user_interface::ui::{field, strip};

pub const HEADER: u32 = (strip::CONTENT_TOP + field::HEIGHT + strip::GAP).unsigned_abs();

pub const MARGIN: u32 = 32;

pub const GAP: u32 = 18;

pub const COVER_WIDE: u32 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
  pub columns: NonZeroU32,
  pub cover: Size<u32>,
  pub left: u32,
  pub rows_seen: NonZeroU32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
  Left,
  Right,
  Up,
  Down,
}

const ACROSS: NonZeroU32 = match NonZeroU32::new(COVER_WIDE + GAP) {
  Some(across) => across,
  None => NonZeroU32::MIN,
};

fn at_least_one(many: u32) -> Result<NonZeroU32, Never> {
  Ok(match NonZeroU32::new(many) {
    Some(many_2) => many_2,
    None => NonZeroU32::MIN,
  })
}

pub fn layout(room: Size<u32>) -> Result<Grid, Never> {
  let usable = room
    .width
    .within_limits_subtract(MARGIN.within_limits_multiply(2));
  let Ok(columns) = at_least_one(usable.within_limits_add(GAP) / ACROSS);
  let gaps = GAP.within_limits_multiply(columns.get().within_limits_subtract(1));
  let wide = usable.within_limits_subtract(gaps) / columns;
  let tall = wide.within_limits_multiply(3).within_limits_divide(2);
  let Ok(row) = at_least_one(tall.within_limits_add(GAP));
  let under = room
    .height
    .within_limits_subtract(HEADER)
    .within_limits_subtract(MARGIN);
  let Ok(rows_seen) = at_least_one(under / row);

  Ok(Grid {
    columns,
    cover: Size {
      width: wide,
      height: tall,
    },
    left: MARGIN,
    rows_seen,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScrollOffset(pub u32);

pub fn position(grid: Grid, at: u32, scroll_offset: ScrollOffset) -> Result<Point<i32>, Never> {
  let ScrollOffset(scroll_offset_2) = scroll_offset;
  let column = at % grid.columns;
  let row = (at / grid.columns).within_limits_subtract(scroll_offset_2);
  let across = grid
    .left
    .within_limits_add(column.within_limits_multiply(grid.cover.width.within_limits_add(GAP)));
  let down = HEADER
    .within_limits_add(row.within_limits_multiply(grid.cover.height.within_limits_add(GAP)));
  let Ok(across_2) = fitted::<u32, i32>(across);
  let Ok(down_2) = fitted::<u32, i32>(down);

  Ok(Point {
    x: across_2,
    y: down_2,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
  pub index: u32,
  pub count: u32,
}

pub fn step_selection(
  selection: Selection,
  columns: NonZeroU32,
  direction: Direction,
) -> Result<u32, Never> {
  let Selection {
    index: at,
    count: many,
  } = selection;
  let last = many.within_limits_subtract(1);
  let columns_2 = columns.get();

  Ok(match direction {
    Direction::Left => at.within_limits_subtract(1),
    Direction::Right => at.within_limits_add(1).min(last),
    Direction::Up => match at.checked_sub(columns_2) {
      Some(above) => above,
      None => at,
    },
    Direction::Down => match at.within_limits_add(columns_2).cmp(&last) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => at.within_limits_add(columns_2),
      core::cmp::Ordering::Greater => at,
    },
  })
}

pub fn scroll_offset(grid: Grid, at: u32, was: ScrollOffset) -> Result<ScrollOffset, Never> {
  let ScrollOffset(was_2) = was;
  let row = at / grid.columns;
  let seen = grid.rows_seen.get();
  let last_seen = was_2.within_limits_add(seen).within_limits_subtract(1);

  Ok(match (row < was_2, row > last_seen) {
    (true, _) => ScrollOffset(row),
    (false, true) => ScrollOffset(row.within_limits_subtract(seen.within_limits_subtract(1))),
    (false, false) => ScrollOffset(was_2),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};

  const DEVICE: Size<u32> = Size {
    width: 1280,
    height: 800,
  };

  #[test]
  fn the_library_holds_as_many_covers_across_as_fit_at_a_thumbs_width() {
    let Ok(grid) = layout(DEVICE);

    assert_eq!(grid.columns.get(), 7);
    assert!(
      grid.cover.width >= COVER_WIDE,
      "a cover is never narrower than the width it was fitted at"
    );
    assert_eq!(
      grid.cover.height,
      grid
        .cover
        .width
        .within_limits_multiply(3)
        .within_limits_divide(2)
    );
    assert_eq!(grid.rows_seen.get(), 2);
  }

  #[test]
  fn the_dpad_reads_the_library_the_way_the_eye_does() {
    let seven = NonZeroU32::MIN.within_limits_add(6);

    assert_eq!(
      step_selection(
        Selection {
          index: 6,
          count: 20
        },
        seven,
        Direction::Right
      ),
      Ok(7),
      "the end of a row goes on to the next one"
    );
    assert_eq!(
      step_selection(
        Selection {
          index: 19,
          count: 20
        },
        seven,
        Direction::Right
      ),
      Ok(19),
      "the last book is the end of the library"
    );
    assert_eq!(
      step_selection(
        Selection {
          index: 3,
          count: 20
        },
        seven,
        Direction::Up
      ),
      Ok(3),
      "the top row has nothing above it"
    );
    assert_eq!(
      step_selection(
        Selection {
          index: 15,
          count: 20
        },
        seven,
        Direction::Down
      ),
      Ok(15),
      "a column that runs out stays put"
    );
    assert_eq!(
      step_selection(
        Selection {
          index: 10,
          count: 20
        },
        seven,
        Direction::Down
      ),
      Ok(17)
    );
  }

  #[test]
  fn the_library_scrolls_only_as_far_as_the_cover_being_stood_on() {
    let Ok(grid) = layout(DEVICE);

    assert_eq!(
      scroll_offset(grid, 15, ScrollOffset(0)),
      Ok(ScrollOffset(1)),
      "the third row brings the second to the top"
    );
    assert_eq!(
      scroll_offset(grid, 9, ScrollOffset(1)),
      Ok(ScrollOffset(1)),
      "a row already in sight moves nothing"
    );
    assert_eq!(scroll_offset(grid, 2, ScrollOffset(1)), Ok(ScrollOffset(0)));
  }
}
