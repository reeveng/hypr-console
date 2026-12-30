//! Dwindle divides one logical rectangle into two tiles. The first tile is on
//! the left or top. Its share is half of Hyprland's split ratio, so a ratio of
//! one gives equal tiles and a ratio of 1.6 gives the first tile four fifths.
//! The caller can apply another split to either tile. Gaps and borders are
//! applied to window rectangles after splitting.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod workspace;
pub mod workspaces;

pub use workspace::{BranchChange, Tile, Workspace, inset_tile};

use console_core_finite_numbers::{FiniteF32, NonZeroPositiveF32, NormalizedF32};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::nearest_f32_from_f64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
  LeftRight,
  TopBottom,
}

#[derive(Debug, Clone, Copy)]
pub enum RatioChange {
  By(FiniteF32),
  To(FiniteF32),
}

#[derive(Debug, Clone, Copy)]
pub struct Split {
  axis: SplitAxis,
  first_share: NormalizedF32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tiles {
  pub first: Rectangle<f64>,
  pub second: Rectangle<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
  InvalidWorkArea,
}

impl Split {
  const MIN_RATIO: f32 = 0.1;
  const MAX_RATIO: f32 = 1.9;

  pub const fn equal(axis: SplitAxis) -> Result<Self, Never> {
    let Ok(first_share) = NormalizedF32::nearest(0.5);

    Ok(Self { axis, first_share })
  }

  pub fn automatic(room: Size<f64>, width_multiplier: NonZeroPositiveF32) -> Result<Self, Never> {
    let weighted_height = room.height * f64::from(f32::from(width_multiplier));
    let axis = match weighted_height.partial_cmp(&room.width) {
      Some(core::cmp::Ordering::Greater) => SplitAxis::TopBottom,
      Some(core::cmp::Ordering::Equal | core::cmp::Ordering::Less) | None => SplitAxis::LeftRight,
    };

    Self::equal(axis)
  }

  pub fn resized(self, change: RatioChange) -> Result<Self, Never> {
    let ratio = match change {
      RatioChange::By(delta) => f32::from(self.first_share) * 2.0 + f32::from(delta),
      RatioChange::To(exact) => f32::from(exact),
    };
    let Ok(first_share) =
      NormalizedF32::nearest(ratio.clamp(Self::MIN_RATIO, Self::MAX_RATIO) * 0.5);

    Ok(Self {
      first_share,
      ..self
    })
  }

  pub const fn toggled(self) -> Result<Self, Never> {
    let axis = match self.axis {
      SplitAxis::LeftRight => SplitAxis::TopBottom,
      SplitAxis::TopBottom => SplitAxis::LeftRight,
    };

    Ok(Self { axis, ..self })
  }

  pub fn tiles(self, area: Rectangle<f64>) -> Result<Tiles, LayoutError> {
    let largest_extent = f64::from(f32::MAX);
    let Ok(end) = area.end();
    let valid = match [end.x, end.y]
      .into_iter()
      .all(|coordinate| coordinate.is_finite())
      .then_some(area.size)
    {
      Some(size) => [size.width, size.height]
        .into_iter()
        .all(|extent| (0.0..=largest_extent).contains(&extent)),
      None => false,
    };
    let work_area = valid.then_some(area).ok_or(LayoutError::InvalidWorkArea)?;
    let Ok(tiles) = self.split(work_area);

    Ok(tiles)
  }

  fn split(self, area: Rectangle<f64>) -> Result<Tiles, Never> {
    let Point { x, y } = area.origin;
    let Size { width, height } = area.size;
    let share = f64::from(f32::from(self.first_share));

    Ok(match self.axis {
      SplitAxis::LeftRight => {
        let Ok(first_width) = nearest_f32_from_f64(width * share);
        let first = f64::from(first_width).min(width);

        Tiles {
          first: Rectangle {
            origin: area.origin,
            size: Size {
              width: first,
              height,
            },
          },
          second: Rectangle {
            origin: Point { x: x + first, y },
            size: Size {
              width: width - first,
              height,
            },
          },
        }
      }
      SplitAxis::TopBottom => {
        let Ok(first_height) = nearest_f32_from_f64(height * share);
        let first = f64::from(first_height).min(height);

        Tiles {
          first: Rectangle {
            origin: area.origin,
            size: Size {
              width,
              height: first,
            },
          },
          second: Rectangle {
            origin: Point { x, y: y + first },
            size: Size {
              width,
              height: height - first,
            },
          },
        }
      }
    })
  }
}
