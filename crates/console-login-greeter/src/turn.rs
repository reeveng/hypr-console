//! The picture drawn the way a person holds the machine, laid onto a panel
//! that may be mounted a quarter turn from it.
//!
//! The Legion Go's panel is taller than it is wide and sits in the machine on
//! its side. A compositor turns every frame for it; with no compositor, this
//! does, once per frame and by the rule `console-core-screen-orientation`
//! walks every point by: what is across the picture is down the panel, and
//! what is down the picture runs back across it. A finger on the panel is
//! reported the panel's way up, so [`on_the_picture`] walks it back the other
//! way.
//!
//! A frame is laid a band at a time. The last frame shown is kept, the new one
//! is held against it, and only the rows between the first and the last that
//! differ are turned onto the panel -- a finger dragged between two dots
//! changes the rows the line runs through and nothing else, and turning the
//! whole picture for it was most of what a frame cost. Pixel-buffer copying
//! applies the same screen orientation that maps touch onto the picture.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::index;
use console_core_pixel_buffers::{PixelTarget, RowLayoutError, copy_rotated_region};
use console_core_screen_orientation::{Mounted, Transform};

const PIXEL: u32 = 4;

fn mounting(panel: Size<u32>) -> Result<Transform, Never> {
  let Ok(mounted) = Mounted::of(panel);

  mounted.transform()
}

pub fn drawn_at(panel: Size<u32>) -> Result<Size<u32>, Never> {
  let Ok(transform) = mounting(panel);

  transform.picture_size(panel)
}

pub fn on_the_picture(panel: Size<u32>, share: Point<f64>) -> Result<Point<f64>, Never> {
  let Ok(transform) = mounting(panel);
  let Ok(drawn) = transform.picture_size(panel);
  let Ok(picture) = transform.onto_picture(share);

  Ok(Point {
    x: picture.x * f64::from(drawn.width),
    y: picture.y * f64::from(drawn.height),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
  pub from: u32,
  pub to: u32,
}

pub fn changed(before: &[u8], now: &[u8], drawn: Size<u32>) -> Result<Option<Rows>, Never> {
  let every = Rows {
    from: 0,
    to: drawn.height,
  };

  match ::core::cmp::PartialOrd::partial_cmp(&(before.len()), &(now.len())) {
    Some(::core::cmp::Ordering::Equal) => {}
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater) | None => {
      return Ok(Some(every));
    }
  }

  changed_find_map(before, now, drawn)
}

fn changed_find_map(before: &[u8], now: &[u8], drawn: Size<u32>) -> Result<Option<Rows>, Never> {
  let Ok(across) = index(drawn.width.within_limits_multiply(PIXEL));
  let pairs = || {
    before
      .chunks_exact(across.max(1))
      .zip(now.chunks_exact(across.max(1)))
  };
  let differing = |(row, (was, is)): (u32, (&[u8], &[u8]))| match Equality::from(was == is) {
    Equality::Equal => None,
    Equality::Unequal => Some(row),
  };
  let first = (0_u32..).zip(pairs()).find_map(differing);
  let last = (0_u32..).zip(pairs()).flat_map(differing).last();

  Ok(match (first, last) {
    (Some(from), Some(last_2)) => Some(Rows {
      from,
      to: last_2.within_limits_add(1),
    }),
    (None, _) | (_, None) => None,
  })
}

#[derive(Debug, Clone, Copy)]
struct Onto {
  transform: Transform,
  panel: Size<u32>,
  pitch: u32,
}

pub fn laid_into(
  picture: &[u8],
  panel: Size<u32>,
  rows: Rows,
  target: &mut [u8],
  pitch: u32,
) -> Result<(), RowLayoutError> {
  let Ok(transform) = mounting(panel);

  laid_at(
    picture,
    Onto {
      transform,
      panel,
      pitch,
    },
    rows,
    target,
  )
}

fn laid_at(
  picture: &[u8],
  onto: Onto,
  rows: Rows,
  target: &mut [u8],
) -> Result<(), RowLayoutError> {
  let Ok(drawn) = onto.transform.picture_size(onto.panel);
  let top = rows.from.min(drawn.height);
  let bottom = rows.to.min(drawn.height);
  let area = Rectangle {
    origin: Point { x: 0, y: top },
    size: Size {
      width: drawn.width,
      height: bottom.within_limits_subtract(top),
    },
  };
  let destination = PixelTarget {
    bytes: target,
    size: onto.panel,
    stride: onto.pitch,
  };

  copy_rotated_region(onto.transform, picture, destination, area)
}

pub fn rotate(picture: &[u8], panel: Size<u32>) -> Result<Vec<u8>, RowLayoutError> {
  let Ok(drawn) = drawn_at(panel);
  let mut laid = vec![0_u8; picture.len()];
  laid_into(
    picture,
    panel,
    Rows {
      from: 0,
      to: drawn.height,
    },
    &mut laid,
    panel.width.within_limits_multiply(PIXEL),
  )?;

  Ok(laid)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

  #[test]
  fn a_wide_panel_is_drawn_on_as_it_is() -> Result<(), RowLayoutError> {
    let panel = Size {
      width: 2,
      height: 1,
    };
    let picture = vec![1, 1, 1, 1, 2, 2, 2, 2];
    let laid = rotate(&picture, panel)?;

    assert_eq!(laid, picture);

    Ok(())
  }

  #[test]
  fn a_tall_panel_gets_the_picture_a_quarter_turn_round() -> Result<(), RowLayoutError> {
    let panel = Size {
      width: 1,
      height: 2,
    };
    let Ok(drawn) = drawn_at(panel);
    let left_then_right = vec![1, 1, 1, 1, 2, 2, 2, 2];
    let laid = rotate(&left_then_right, panel)?;

    assert_eq!(
      drawn,
      Size {
        width: 2,
        height: 1
      }
    );
    assert_eq!(laid, vec![2, 2, 2, 2, 1, 1, 1, 1]);

    Ok(())
  }

  #[test]
  fn a_finger_on_a_turned_panel_lands_on_the_pixel_drawn_under_it() -> Result<(), &'static str> {
    let panel = Size {
      width: 3,
      height: 5,
    };
    let Ok(drawn) = drawn_at(panel);
    let Ok(from) = console_core_number_conversion::index(
      2_u32
        .within_limits_multiply(5)
        .within_limits_add(1)
        .within_limits_multiply(4),
    );
    let mut picture = [0_u8; 60];

    for byte in picture.iter_mut().skip(from).take(4) {
      *byte = 9;
    }

    let laid = rotate(&picture, panel).map_err(|_| "invalid picture layout")?;
    let (lit, _) = (0_u32..)
      .zip(laid.as_chunks::<4>().0)
      .find(|(_, pixel)| pixel.first() == Some(&9))
      .ok_or("the pixel went nowhere")?;
    let (column, row) = (lit.rem_euclid(3), lit.div_euclid(3));
    let share = Point {
      x: (f64::from(column) + 0.5) / 3.0,
      y: (f64::from(row) + 0.5) / 5.0,
    };
    let Ok(found) = on_the_picture(panel, share);

    assert_eq!(
      drawn,
      Size {
        width: 5,
        height: 3
      }
    );
    assert_eq!((found.x.floor(), found.y.floor()), (1.0, 2.0));

    Ok(())
  }

  #[test]
  fn only_the_rows_that_differ_are_a_change() {
    let drawn = Size {
      width: 2,
      height: 4,
    };
    let before = vec![0_u8; 32];
    let mut now = before.clone();

    for byte in now.iter_mut().skip(8).take(12) {
      *byte = 1;
    }

    let Ok(band) = changed(&before, &now, drawn);
    let Ok(still) = changed(&before, &before, drawn);

    assert_eq!(band, Some(Rows { from: 1, to: 3 }));
    assert_eq!(still, None);
  }

  #[test]
  fn a_band_laid_at_any_turn_is_the_picture_under_each_pixel_of_it_and_nothing_else()
  -> Result<(), RowLayoutError> {
    let panel = Size {
      width: 3,
      height: 5,
    };
    let picture: Vec<u8> = (1_u8..=60).collect();
    let rows = Rows { from: 1, to: 3 };

    for transform in console_core_screen_orientation::EVERY {
      let Ok(drawn) = transform.picture_size(panel);
      let mut laid = vec![0_u8; 60];
      laid_at(
        &picture,
        Onto {
          transform,
          panel,
          pitch: 12,
        },
        rows,
        &mut laid,
      )?;

      for ((down, across), spot) in (0_u32..5)
        .flat_map(|down| (0_u32..3).map(move |across| (down, across)))
        .zip(laid.as_chunks::<4>().0)
      {
        let Ok(under) = transform.pixel_on_picture(panel, Point { x: across, y: down });
        let picked = under
          .y
          .within_limits_multiply(drawn.width)
          .within_limits_add(under.x)
          .within_limits_multiply(PIXEL)
          .within_limits_add(1);
        let Ok(first) = console_core_number_conversion::fitted::<u32, u8>(picked);

        match console_core_arithmetic::checked_in(under.y, rows.from..rows.to) {
          Ok(_) => assert_eq!(
            spot.first(),
            Some(&first),
            "{transform:?} at {across},{down}"
          ),
          Err(_refused) => assert_eq!(
            *spot,
            [0, 0, 0, 0],
            "{transform:?} drew outside the band at {across},{down}"
          ),
        }
      }
    }

    Ok(())
  }

  #[test]
  fn a_zero_width_panel_leaves_the_row_untouched() -> Result<(), RowLayoutError> {
    let mut target = [9_u8; 4];
    laid_at(
      &[1, 2, 3, 4],
      Onto {
        transform: Transform::Normal,
        panel: Size {
          width: 0,
          height: 1,
        },
        pitch: 4,
      },
      Rows { from: 0, to: 1 },
      &mut target,
    )?;

    assert_eq!(target, [9; 4]);

    Ok(())
  }

  #[test]
  fn a_band_laid_on_a_turned_panel_is_the_whole_turn_there_and_nothing_elsewhere()
  -> Result<(), RowLayoutError> {
    let panel = Size {
      width: 2,
      height: 3,
    };
    let picture: Vec<u8> = (1_u8..=24).collect();
    let whole = rotate(&picture, panel)?;
    let mut laid = vec![0_u8; 24];
    laid_into(&picture, panel, Rows { from: 1, to: 2 }, &mut laid, 8)?;

    for ((whole_2, laid_2), column) in whole
      .as_chunks::<4>()
      .0
      .iter()
      .zip(laid.as_chunks::<4>().0.iter())
      .zip([0_u8, 1, 0, 1, 0, 1])
    {
      match column {
        1 => assert_eq!(whole_2, laid_2),
        _ => assert_eq!(*laid_2, [0, 0, 0, 0]),
      }
    }

    Ok(())
  }
}
