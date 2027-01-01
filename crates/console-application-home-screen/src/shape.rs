//! Size home-screen tiles from the space Wayland gives the grid and the chosen
//! row and column counts. Each tile, including its label, fits inside its cell.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_geometry::Point;
use console_core_never::Never;

use crate::Spot;

const NO_ROOM: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
  pub columns: u32,
  pub rows: u32,
}

impl Default for Shape {
  fn default() -> Self {
    Shape::USUAL
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Value<'a>(&'a str);

impl Shape {
  pub const USUAL: Shape = Shape {
    columns: 5,
    rows: 3,
  };

  pub const USUAL_TALLER: Shape = Shape {
    columns: 3,
    rows: 5,
  };

  pub fn usual(standing: console_device_screen::Shape) -> Result<Shape, Never> {
    Ok(match standing {
      console_device_screen::Shape::Wider => Shape::USUAL,
      console_device_screen::Shape::Taller => Shape::USUAL_TALLER,
    })
  }

  pub const COLUMNS: std::ops::RangeInclusive<u32> = 2..=10;

  pub const ROWS: std::ops::RangeInclusive<u32> = 2..=10;

  pub fn columns_for(
    standing: console_device_screen::Shape,
  ) -> Result<std::ops::RangeInclusive<u32>, Never> {
    Ok(match standing {
      console_device_screen::Shape::Wider => 3..=9,
      console_device_screen::Shape::Taller => 2..=6,
    })
  }

  pub fn rows_for(
    standing: console_device_screen::Shape,
  ) -> Result<std::ops::RangeInclusive<u32>, Never> {
    Ok(match standing {
      console_device_screen::Shape::Wider => 2..=6,
      console_device_screen::Shape::Taller => 3..=10,
    })
  }

  pub fn fitted_to(self, standing: console_device_screen::Shape) -> Result<Shape, Never> {
    let Ok(across) = Shape::columns_for(standing);
    let Ok(down) = Shape::rows_for(standing);
    let Ok(columns) = clamped(self.columns, across);
    let Ok(rows) = clamped(self.rows, down);

    Ok(Shape { columns, rows })
  }

  pub fn with_columns(self, columns: u32) -> Result<Shape, Never> {
    let columns_2 = clamped(columns, Shape::COLUMNS)?;

    Ok(Shape {
      columns: columns_2,
      ..self
    })
  }

  pub fn with_rows(self, rows: u32) -> Result<Shape, Never> {
    let rows_2 = clamped(rows, Shape::ROWS)?;

    Ok(Shape {
      rows: rows_2,
      ..self
    })
  }

  pub fn squares(self) -> Result<u32, Never> {
    Ok(self.columns.within_limits_multiply(self.rows))
  }

  pub fn serialize(self) -> Result<String, Never> {
    Ok(format!("columns {}\nrows {}\n", self.columns, self.rows))
  }

  fn with_field(self, word: &str, value: Value<'_>) -> Result<Shape, Never> {
    let value_2 = value.0;

    match word {
      "columns" => self.with_columns_word(value_2),
      "rows" => self.with_rows_word(value_2),
      _ => Ok(self),
    }
  }

  fn with_columns_word(self, value: &str) -> Result<Shape, Never> {
    match value.parse() {
      Ok(columns) => self.with_columns(columns),
      Err(_not_a_number) => Ok(self),
    }
  }

  fn with_rows_word(self, value: &str) -> Result<Shape, Never> {
    match value.parse() {
      Ok(rows) => self.with_rows(rows),
      Err(_not_a_number) => Ok(self),
    }
  }

  pub fn read(said: &str, standing: console_device_screen::Shape) -> Result<Shape, Never> {
    let usual = Shape::usual(standing)?;

    let said_2 = said
      .lines()
      .flat_map(|line| line.trim().split_once(char::is_whitespace))
      .try_fold(usual, |shape, (word, value)| {
        shape.with_field(word, Value(value.trim()))
      })?;

    said_2.fitted_to(standing)
  }
}

fn clamped(asked: u32, range: std::ops::RangeInclusive<u32>) -> Result<u32, Never> {
  Ok(asked.clamp(*range.start(), *range.end()))
}

pub const NAMED: &str = "home-screen";

pub const NAMED_TALLER: &str = "home-screen-taller";

pub fn at(
  home: &std::path::Path,
  standing: console_device_screen::Shape,
) -> Result<std::path::PathBuf, Never> {
  let Ok(ours) = console_device_locations::Base::Configuration.application_under(home);

  Ok(match standing {
    console_device_screen::Shape::Wider => ours.join(NAMED),
    console_device_screen::Shape::Taller => ours.join(NAMED_TALLER),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Square {
  span: i32,
  pub icon: i32,
  pub named: i32,
  pub padding: i32,
  pub margin: i32,
  pub rounding: i32,
  spacing: i32,
}

pub const BORDER: i32 = 2;

const INSET: i32 = 16;
const SIDES: i32 = 40;
const DOTS: i32 = 28;

pub fn square(room: (i32, i32), shape: Shape) -> Result<Square, Never> {
  let Ok((across, down)) = cell(room, shape);
  let span = across.min(down);
  let margin = span.within_limits_divide(8);
  let plate = span.within_limits_subtract(margin.within_limits_multiply(2));
  let padding = plate.within_limits_divide(8);
  let named = plate.within_limits_divide(9).min(22);
  let spacing = plate.within_limits_divide(20).min(8);
  let line = named.within_limits_multiply(4).within_limits_divide(3);
  let icon = plate
    .within_limits_subtract(padding.within_limits_multiply(2))
    .within_limits_subtract(spacing)
    .within_limits_subtract(line);

  Ok(Square {
    span,
    icon,
    named,
    padding,
    margin,
    rounding: plate.within_limits_divide(8),
    spacing,
  })
}

fn sides(width: i32) -> Result<i32, Never> {
  Ok(width.max(0).within_limits_divide(8).min(SIDES))
}

fn inset(height: i32) -> Result<i32, Never> {
  Ok(height.max(0).within_limits_divide(8).min(INSET))
}

pub fn grid(room: (i32, i32)) -> Result<(i32, i32), Never> {
  let Ok(side) = sides(room.0);
  let Ok(inset) = inset(room.1);
  let dots = room.1.max(0).within_limits_divide(4).min(DOTS);

  Ok((
    room
      .0
      .max(0)
      .within_limits_subtract(side.within_limits_multiply(2)),
    room
      .1
      .max(0)
      .within_limits_subtract(inset.within_limits_multiply(2))
      .within_limits_subtract(dots),
  ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plate {
  pub at: Point<i32>,
  pub size: console_core_geometry::Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
  pub plate: Plate,
  pub icon: Plate,
  pub named: Point<i32>,
  pub line: u32,
}

pub fn layout(room: (i32, i32), shape: Shape, spot: Spot) -> Result<Layout, Never> {
  let Ok(drawn) = square(room, shape);
  let Ok((across, down)) = cell(room, shape);
  let Ok(column) = console_core_number_conversion::fitted::<_, i32>(spot.column);
  let Ok(row) = console_core_number_conversion::fitted::<_, i32>(spot.row);
  let Ok(side) = sides(room.0);
  let Ok(inset) = inset(room.1);

  let at = Point {
    x: side
      .within_limits_add(across.within_limits_multiply(column))
      .within_limits_add(
        across
          .within_limits_subtract(drawn.span)
          .within_limits_divide(2),
      )
      .within_limits_add(drawn.margin),
    y: inset
      .within_limits_add(down.within_limits_multiply(row))
      .within_limits_add(
        down
          .within_limits_subtract(drawn.span)
          .within_limits_divide(2),
      )
      .within_limits_add(drawn.margin),
  };
  let plate_span = drawn
    .span
    .within_limits_subtract(drawn.margin.within_limits_multiply(2));
  let Ok(plate) = up(plate_span);
  let Ok(icon) = up(drawn.icon);
  let Ok(line) = up(
    drawn
      .named
      .within_limits_multiply(4)
      .within_limits_divide(3),
  );
  let icon_left = at.x.within_limits_add(
    plate_span
      .within_limits_subtract(drawn.icon)
      .within_limits_divide(2),
  );
  let icon_top = at.y.within_limits_add(drawn.padding);

  Ok(Layout {
    plate: Plate {
      at,
      size: console_core_geometry::Size {
        width: plate,
        height: plate,
      },
    },
    icon: Plate {
      at: Point {
        x: icon_left,
        y: icon_top,
      },
      size: console_core_geometry::Size {
        width: icon,
        height: icon,
      },
    },
    named: Point {
      x: at.x,
      y: icon_top
        .within_limits_add(drawn.icon)
        .within_limits_add(drawn.spacing),
    },
    line,
  })
}

pub fn cell(room: (i32, i32), shape: Shape) -> Result<(i32, i32), Never> {
  let pane = grid(room)?;
  let columns = i32_of(shape.columns)?;
  let rows = i32_of(shape.rows)?;

  let Ok(across) = divided(self::DividedArguments {
    room: pane.0,
    count: columns,
  });
  let Ok(down) = divided(self::DividedArguments {
    room: pane.1,
    count: rows,
  });

  Ok((across.max(0), down.max(0)))
}

fn divided(DividedArguments { room, count }: DividedArguments) -> Result<i32, Never> {
  Ok(match room.checked_div(count) {
    Some(size) => size,
    None => NO_ROOM,
  })
}

struct DividedArguments {
  room: i32,
  count: i32,
}

pub fn over(room: (i32, i32), at: Point<i32>) -> Result<crate::On, Never> {
  let pane = grid(room)?;
  let Ok(side) = sides(room.0);
  let Ok(inset) = inset(room.1);
  let right = side.within_limits_add(pane.0);
  let bottom = inset.within_limits_add(pane.1);

  crate::On::within((at.y, inset..bottom), (at.x, side..right))
}

pub fn dotted(room: (i32, i32)) -> Result<Point<i32>, Never> {
  let pane = grid(room)?;

  let Ok(inset) = inset(room.1);

  Ok(Point {
    x: room.0.within_limits_divide(2),
    y: pane.1.within_limits_add(inset.within_limits_multiply(2)),
  })
}

fn up(many: i32) -> Result<u32, Never> {
  console_core_number_conversion::fitted(many.max(0))
}

fn i32_of(many: u32) -> Result<i32, Never> {
  console_core_number_conversion::fitted(many.max(1))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::On;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};

  fn out(many: u32) -> Result<i32, Never> {
    console_core_number_conversion::fitted(many)
  }

  const ROOM: (i32, i32) = (1024, 600);

  const ROOMS: [((i32, i32), console_device_screen::Shape); 2] = [
    ((1024, 600), console_device_screen::Shape::Wider),
    ((600, 1024), console_device_screen::Shape::Taller),
  ];

  #[test]
  fn a_machine_no_one_has_asked_gets_the_grid_the_home_screen_was_written_as() {
    assert_eq!(Shape::USUAL.columns, 5);
    assert_eq!(Shape::USUAL.rows, 3);
    assert_eq!(Shape::default(), Shape::USUAL);
  }

  #[test]
  fn increasing_the_available_room_makes_the_tiles_bigger() {
    let Ok(here) = square(ROOM, Shape::USUAL);
    let Ok(larger) = square((2048, 1200), Shape::USUAL);
    let Ok(squeezed_by_the_bar) = square((1024, 540), Shape::USUAL);

    assert!(squeezed_by_the_bar.icon < here.icon);
    assert!(here.icon < larger.icon);
  }

  #[test]
  fn dividing_the_room_further_draws_them_smaller() {
    let Ok(wider) = Shape::USUAL.with_columns(8);
    let Ok(more_rows) = Shape::USUAL.with_rows(5);
    let Ok(five) = square(ROOM, Shape::USUAL);
    let Ok(eight) = square(ROOM, wider);
    let Ok(deeper) = square(ROOM, more_rows);

    assert!(eight.icon < five.icon, "{eight:?} is not under {five:?}");
    assert!(deeper.icon < five.icon, "{deeper:?} is not under {five:?}");
  }

  #[test]
  fn tiles_fit_their_cells_even_on_a_small_display() {
    for (room, standing) in ROOMS.into_iter().chain([
      ((375, 210), console_device_screen::Shape::Wider),
      ((210, 375), console_device_screen::Shape::Taller),
      ((33, 22), console_device_screen::Shape::Wider),
      ((0, 0), console_device_screen::Shape::Taller),
    ]) {
      let Ok(across) = Shape::columns_for(standing);
      let Ok(down) = Shape::rows_for(standing);

      for columns in across {
        for rows in down.clone() {
          let shape = Shape { columns, rows };
          let Ok(()) = assert_squares_inside_room(room, shape);
        }
      }
    }
  }

  fn assert_squares_inside_room(room: (i32, i32), shape: Shape) -> Result<(), Never> {
    let Ok((across, down)) = cell(room, shape);
    let Ok(side) = sides(room.0);
    let Ok(inset) = inset(room.1);

    for row in 0..shape.rows {
      for column in 0..shape.columns {
        let Ok(()) = assert_square(room, shape, (across, down), (side, inset), (row, column));
      }
    }

    Ok(())
  }

  fn assert_square(
    room: (i32, i32),
    shape: Shape,
    cell: (i32, i32),
    origin: (i32, i32),
    at: (u32, u32),
  ) -> Result<(), Never> {
    let (across, down) = cell;
    let (side, inset) = origin;
    let (row, column) = at;
    let spot = Spot {
      pane: 0,
      row,
      column,
    };
    let Ok(laid) = layout(room, shape, spot);
    let Ok(wide) = out(laid.plate.size.width);
    let Ok(tall) = out(laid.plate.size.height);
    let Ok(column_2) = out(column);
    let Ok(row_2) = out(row);
    let left = side.within_limits_add(across.within_limits_multiply(column_2));
    let top = inset.within_limits_add(down.within_limits_multiply(row_2));
    let right = laid.plate.at.x.within_limits_add(wide);
    let bottom = laid.plate.at.y.within_limits_add(tall);

    assert_eq!(wide, tall);
    assert!(
      matches!(
        (
          laid.plate.at.x >= left,
          right <= left.within_limits_add(across)
        ),
        (true, true)
      ),
      "{room:?} {spot:?}: {laid:?}"
    );
    assert!(
      matches!(
        (
          laid.plate.at.y >= top,
          bottom <= top.within_limits_add(down)
        ),
        (true, true)
      ),
      "{room:?} {spot:?}: {laid:?}"
    );
    assert!(right <= room.0, "{room:?} {spot:?}: {laid:?}");
    assert!(bottom <= room.1, "{room:?} {spot:?}: {laid:?}");

    let Ok(icon) = out(laid.icon.size.height);
    let Ok(line) = out(laid.line);
    assert!(laid.icon.at.x >= laid.plate.at.x);
    assert!(laid.icon.at.x.within_limits_add(icon) <= right);
    assert!(laid.icon.at.y >= laid.plate.at.y);
    assert!(laid.named.y >= laid.icon.at.y.within_limits_add(icon));
    assert!(laid.named.y.within_limits_add(line) <= bottom);

    Ok(())
  }

  #[test]
  fn the_square_beside_this_one_does_not_touch_it() {
    let shape = Shape::USUAL;
    let Ok(here) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
    );
    let Ok(beside) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: 0,
        column: 1,
      },
    );
    let Ok(under) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: 1,
        column: 0,
      },
    );
    let Ok(wide) = out(here.plate.size.width);
    let Ok(tall) = out(here.plate.size.height);

    assert!(
      here.plate.at.x.within_limits_add(wide) < beside.plate.at.x,
      "{here:?} {beside:?}"
    );
    assert!(
      here.plate.at.y.within_limits_add(tall) < under.plate.at.y,
      "{here:?} {under:?}"
    );
  }

  #[test]
  fn the_gap_between_two_squares_is_still_the_grid_and_the_margin_round_it_is_not() {
    let shape = Shape::USUAL;
    let Ok(here) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: 0,
        column: 0,
      },
    );
    let Ok(under) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: 1,
        column: 0,
      },
    );
    let Ok(tall) = out(here.plate.size.height);
    let bottom = here.plate.at.y.within_limits_add(tall);
    let gap = under.plate.at.y.within_limits_subtract(bottom);
    let between = Point {
      x: here.plate.at.x,
      y: bottom.within_limits_add(gap.div_euclid(2)),
    };

    assert_eq!(over(ROOM, between), Ok(On::TheGrid), "{between:?}");
    assert_eq!(over(ROOM, Point { x: 2, y: 300 }), Ok(On::OutsideGrid));
    assert_eq!(
      over(
        ROOM,
        Point {
          x: 500,
          y: ROOM.1.within_limits_subtract(2)
        }
      ),
      Ok(On::OutsideGrid)
    );
  }

  #[test]
  fn the_pane_dots_are_under_the_bottom_row_and_not_over_it() {
    let shape = Shape::USUAL;
    let Ok(bottom) = layout(
      ROOM,
      shape,
      Spot {
        pane: 0,
        row: shape.rows.within_limits_subtract(1),
        column: 0,
      },
    );
    let Ok(dots) = dotted(ROOM);
    let Ok(tall) = out(bottom.plate.size.height);

    assert!(
      dots.y >= bottom.plate.at.y.within_limits_add(tall),
      "{dots:?} over {bottom:?}"
    );
    assert!(dots.y < ROOM.1, "{dots:?} is off the bottom of {ROOM:?}");
    assert_eq!(dots.x, ROOM.0.div_euclid(2));
  }

  #[test]
  fn a_shape_survives_being_written_down_and_read_back() {
    let Ok(wide) = Shape::USUAL.with_columns(7);
    let Ok(shape) = wide.with_rows(4);
    let Ok(written) = shape.serialize();

    assert_eq!(
      Shape::read(&written, console_device_screen::Shape::Wider),
      Ok(shape)
    );
  }

  #[test]
  fn what_the_file_does_not_say_is_the_usual_answer() {
    let Ok(seven) = Shape::read("columns 7\nsize huge", console_device_screen::Shape::Wider);

    assert_eq!(
      Shape::read("", console_device_screen::Shape::Wider),
      Ok(Shape::USUAL)
    );
    assert_eq!(seven.columns, 7);
    assert_eq!(seven.rows, Shape::USUAL.rows);
    assert_eq!(
      Shape::read("columns seven", console_device_screen::Shape::Wider),
      Ok(Shape::USUAL),
      "not a number"
    );
    assert_eq!(
      Shape::read("wallpaper yes", console_device_screen::Shape::Wider),
      Ok(Shape::USUAL),
      "not ours"
    );
  }

  #[test]
  fn a_shape_asked_for_off_the_ends_stays_on_them() {
    assert_eq!(
      Shape::USUAL.with_columns(0).map(|shape| shape.columns),
      Ok(*Shape::COLUMNS.start())
    );
    assert_eq!(
      Shape::USUAL.with_columns(99).map(|shape| shape.columns),
      Ok(*Shape::COLUMNS.end())
    );
    assert_eq!(
      Shape::USUAL.with_rows(0).map(|shape| shape.rows),
      Ok(*Shape::ROWS.start())
    );
    assert_eq!(
      Shape::USUAL.with_rows(99).map(|shape| shape.rows),
      Ok(*Shape::ROWS.end())
    );
    let Ok(wide) = Shape::columns_for(console_device_screen::Shape::Wider);

    assert_eq!(
      Shape::read("columns 200", console_device_screen::Shape::Wider).map(|shape| shape.columns),
      Ok(*wide.end())
    );
  }

  #[test]
  fn the_shape_is_written_under_her_own_home() {
    let Ok(at) = at(
      std::path::Path::new("/home/someone"),
      console_device_screen::Shape::Wider,
    );

    assert!(
      at.starts_with("/home/someone/.config/console"),
      "{}",
      at.display()
    );
  }

  #[test]
  fn a_grid_read_back_is_one_that_fits_the_way_the_screen_stands() {
    let Ok(wide) = Shape::read("columns 10\nrows 10\n", console_device_screen::Shape::Wider);
    let Ok(tall) = Shape::read("columns 10\nrows 10\n", console_device_screen::Shape::Taller);

    assert_eq!((wide.columns, wide.rows), (9, 6));
    assert_eq!((tall.columns, tall.rows), (6, 10));
  }

  #[test]
  fn a_screen_stood_on_its_end_starts_with_the_grid_turned() {
    let Ok(taller) = Shape::read("", console_device_screen::Shape::Taller);

    assert_eq!(taller.columns, Shape::USUAL.rows);
    assert_eq!(taller.rows, Shape::USUAL.columns);
    assert_eq!(
      Shape::read("columns 4", console_device_screen::Shape::Taller).map(|shape| shape.rows),
      Ok(Shape::USUAL.columns)
    );
  }

  #[test]
  fn each_way_up_keeps_its_own_grid_and_the_wide_one_keeps_the_file_it_always_had() {
    let home = std::path::Path::new("/home/someone");
    let Ok(wider) = at(home, console_device_screen::Shape::Wider);
    let Ok(taller) = at(home, console_device_screen::Shape::Taller);

    assert_ne!(wider, taller);
    assert_eq!(
      wider.file_name().and_then(|name| name.to_str()),
      Some(NAMED)
    );
  }
}
