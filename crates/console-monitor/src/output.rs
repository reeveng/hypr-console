//! Logical display geometry and projection onto a physical pixel grid.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use core::cmp::Ordering;
use core::ops::Bound::{Excluded, Unbounded};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct OutputId(pub u32);

impl OutputId {
  pub const PRIMARY: Self = Self(1);
}

#[doc = "Power applied to the presentation outputs of a desktop session."]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Power {
  #[default]
  On,
  Off,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModePreference {
  pub size: Size<u32>,
  pub refresh_millihertz: Option<u32>,
}

impl ModePreference {
  #[doc = "Millihertz distance from the requested refresh within half a hertz."]
  pub fn rank(self, size: Size<u32>, refresh_millihertz: u32) -> Result<Option<u32>, Never> {
    match Equality::from(size == self.size) {
      Equality::Unequal => return Ok(None),
      Equality::Equal => {}
    }

    Ok(match self.refresh_millihertz {
      Some(requested) => {
        let distance = requested.abs_diff(refresh_millihertz);
        (distance <= 500).then_some(distance)
      }
      None => Some(0),
    })
  }
}

#[derive(Clone, Copy)]
pub struct Placement {
  pub size: Size<u32>,
  pub position: Option<Point<i32>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PositionConflict {
  Overlap,
  OutsideRange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlacedOutput {
  pub origin: Point<i32>,
  pub conflict: Option<PositionConflict>,
}

#[derive(Clone, Copy)]
struct Bounds {
  left: i64,
  right: i64,
  top: i64,
  bottom: i64,
}

enum Intersection {
  Overlap,
  Disjoint,
}

impl From<bool> for Intersection {
  fn from(overlaps: bool) -> Self {
    match overlaps {
      true => Self::Overlap,
      false => Self::Disjoint,
    }
  }
}

impl Bounds {
  fn at(origin: Point<i32>, size: Size<u32>) -> Result<Self, Never> {
    let left = i64::from(origin.x);
    let top = i64::from(origin.y);

    Ok(Self {
      left,
      top,
      right: left.within_limits_add(i64::from(size.width)),
      bottom: top.within_limits_add(i64::from(size.height)),
    })
  }

  fn intersection(self, other: Self) -> Result<Intersection, Never> {
    Ok(Intersection::from(
      [
        (self.left, other.right),
        (other.left, self.right),
        (self.top, other.bottom),
        (other.top, self.bottom),
      ]
      .into_iter()
      .all(|(lower, upper)| lower < upper),
    ))
  }
}

enum PlacementDecision {
  Fixed(Point<i32>),
  Automatic(Option<PositionConflict>),
}

#[derive(Default)]
struct Reservations {
  by_right_and_bottom: BTreeMap<i64, BTreeMap<i64, Vec<Point<i64>>>>,
  bounds: Vec<Bounds>,
}

impl Reservations {
  fn reserve(&mut self, output: Placement) -> Result<PlacementDecision, Never> {
    let position = match output.position {
      Some(position) => position,
      None => return Ok(PlacementDecision::Automatic(None)),
    };
    let Ok(bounds) = Bounds::at(position, output.size);

    self.reserve_with_bounds(position, bounds)
  }

  fn reserve_with_bounds(
    &mut self,
    position: Point<i32>,
    bounds: Bounds,
  ) -> Result<PlacementDecision, Never> {
    match bounds.right.max(bounds.bottom).cmp(&i64::from(i32::MAX)) {
      Ordering::Greater => {
        return Ok(PlacementDecision::Automatic(Some(
          PositionConflict::OutsideRange,
        )));
      }
      Ordering::Less | Ordering::Equal => {}
    }

    let Ok(intersection) = self.intersection(bounds);

    match intersection {
      Intersection::Overlap => {
        return Ok(PlacementDecision::Automatic(Some(
          PositionConflict::Overlap,
        )));
      }
      Intersection::Disjoint => {}
    }

    self
      .by_right_and_bottom
      .entry(bounds.right)
      .or_default()
      .entry(bounds.bottom)
      .or_default()
      .push(Point {
        x: bounds.left,
        y: bounds.top,
      });
    self.bounds.push(bounds);

    Ok(PlacementDecision::Fixed(position))
  }

  #[doc = "Use the far edges to skip rectangles completely to the left or above the candidate."]
  fn intersection(&self, candidate: Bounds) -> Result<Intersection, Never> {
    let overlap = self
      .by_right_and_bottom
      .range((Excluded(candidate.left), Unbounded))
      .flat_map(|(_, column)| column.range((Excluded(candidate.top), Unbounded)))
      .flat_map(|(_, origins)| origins)
      .any(|origin| {
        [(origin.x, candidate.right), (origin.y, candidate.bottom)]
          .into_iter()
          .all(|(lower, upper)| lower < upper)
      });

    Ok(Intersection::from(overlap))
  }
}

#[doc = "Reserve explicit rectangles before laying out automatic displays at y = 0."]
pub fn place_outputs(outputs: &[Placement]) -> Result<Vec<PlacedOutput>, Never> {
  let mut reservations = Reservations::default();
  let mut decisions = Vec::with_capacity(outputs.len());

  for &output in outputs {
    let Ok(decision) = reservations.reserve(output);
    decisions.push(decision);
  }

  let mut blockers = reservations.bounds;
  blockers.sort_by_key(|bounds| bounds.left);
  let mut next = 0_i64;
  let mut placed = Vec::with_capacity(outputs.len());

  for (output, decision) in outputs.iter().zip(decisions) {
    let result = match decision {
      PlacementDecision::Fixed(origin) => PlacedOutput {
        origin,
        conflict: None,
      },
      PlacementDecision::Automatic(conflict) => {
        let Ok((x, following)) = next_automatic_position(next, output.size, &blockers);
        next = following;

        PlacedOutput {
          origin: Point { x, y: 0 },
          conflict,
        }
      }
    };
    placed.push(result);
  }

  Ok(placed)
}

fn next_automatic_position(
  mut left: i64,
  size: Size<u32>,
  blockers: &[Bounds],
) -> Result<(i32, i64), Never> {
  let width = i64::from(size.width);
  let height = i64::from(size.height);

  for &blocker in blockers {
    let current = Bounds {
      left,
      right: left.within_limits_add(width),
      top: 0,
      bottom: height,
    };
    let Ok(intersection) = current.intersection(blocker);

    match intersection {
      Intersection::Overlap => left = blocker.right,
      Intersection::Disjoint => {}
    }
  }

  let Ok(x) = fitted(left);
  Ok((x, left.within_limits_add(width)))
}

pub fn nearest_point(
  position: Point<i32>,
  outputs: impl IntoIterator<Item = Rectangle<i32>>,
) -> Result<Option<Point<i32>>, Never> {
  let candidates = outputs.into_iter().flat_map(|area| {
    let Ok(end) = area.end();

    match (area.origin.x.cmp(&end.x), area.origin.y.cmp(&end.y)) {
      (Ordering::Less, Ordering::Less) => Some(Point {
        x: position
          .x
          .clamp(area.origin.x, end.x.within_limits_subtract(1)),
        y: position
          .y
          .clamp(area.origin.y, end.y.within_limits_subtract(1)),
      }),
      (Ordering::Equal | Ordering::Greater, _)
      | (Ordering::Less, Ordering::Equal | Ordering::Greater) => None,
    }
  });

  Ok(candidates.min_by_key(|point| {
    let x = u64::from(point.x.abs_diff(position.x));
    let y = u64::from(point.y.abs_diff(position.y));

    x.within_limits_multiply(x)
      .within_limits_add(y.within_limits_multiply(y))
  }))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DisplayScale(u16);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidScale {
  Zero,
}

impl Default for DisplayScale {
  fn default() -> Self {
    Self(100)
  }
}

impl DisplayScale {
  pub fn from_percent(percent: u16) -> Result<Self, InvalidScale> {
    match percent {
      0 => Err(InvalidScale::Zero),
      positive => Ok(Self(positive)),
    }
  }

  pub const fn percent(self) -> Result<u16, Never> {
    Ok(self.0)
  }

  fn logical(self, pixels: u32) -> Result<u32, Never> {
    let percent = u64::from(self.0);
    let requested = u64::from(pixels).within_limits_multiply(100);
    let rounded = requested
      .within_limits_add(percent.within_limits_divide(2))
      .within_limits_divide(percent);
    let Ok(units) = fitted::<u64, u32>(rounded);

    Ok(match pixels {
      0 => 0,
      _ => units.max(1),
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputGeometry {
  pub pixels: Size<u32>,
  pub logical: Size<u32>,
}

impl OutputGeometry {
  pub fn scaled(pixels: Size<u32>, scale: DisplayScale) -> Result<Self, Never> {
    let Ok(width) = scale.logical(pixels.width);
    let Ok(height) = scale.logical(pixels.height);

    Ok(Self {
      pixels,
      logical: Size { width, height },
    })
  }

  pub fn pixel_region(self, area: Rectangle<i32>) -> Result<Option<Rectangle<u32>>, Never> {
    let Ok(logical) = area.bounds();
    let Ok(region) = self.pixel_bounds(logical);

    Ok(region.map(|bounds| {
      let Ok(origin) = bounds.top_left();
      let Ok(size) = bounds.size();

      Rectangle { origin, size }
    }))
  }

  pub fn pixel_bounds(
    self,
    area: console_core_geometry::Bounds<i32>,
  ) -> Result<Option<console_core_geometry::Bounds<u32>>, Never> {
    let horizontal = AxisProjection {
      logical: self.logical.width,
      pixels: self.pixels.width,
    };
    let vertical = AxisProjection {
      logical: self.logical.height,
      pixels: self.pixels.height,
    };
    let Ok(left) = horizontal.clipped_edge(area.x0);
    let Ok(right) = horizontal.clipped_edge(area.x1);
    let Ok(top) = vertical.clipped_edge(area.y0);
    let Ok(bottom) = vertical.clipped_edge(area.y1);

    Ok(match (left.cmp(&right), top.cmp(&bottom)) {
      (Ordering::Less, Ordering::Less) => Some(console_core_geometry::Bounds {
        x0: left,
        y0: top,
        x1: right,
        y1: bottom,
      }),
      (Ordering::Equal | Ordering::Greater, _)
      | (Ordering::Less, Ordering::Equal | Ordering::Greater) => None,
    })
  }
}

pub struct AxisProjection {
  pub logical: u32,
  pub pixels: u32,
}

impl AxisProjection {
  pub fn edge(&self, coordinate: i32) -> Result<i64, Never> {
    Ok(
      i64::from(coordinate)
        .within_limits_multiply(i64::from(self.pixels))
        .div_euclid(i64::from(self.logical.max(1))),
    )
  }

  fn clipped_edge(&self, coordinate: i32) -> Result<u32, Never> {
    let Ok(edge) = self.edge(coordinate);

    fitted(edge.clamp(0, i64::from(self.pixels)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn explicit_positions_are_reserved_before_automatic_arrangement() {
    let standard = Size {
      width: 800,
      height: 480,
    };
    let Ok(layout) = place_outputs(&[
      Placement {
        size: standard,
        position: None,
      },
      Placement {
        size: standard,
        position: Some(Point { x: -800, y: 0 }),
      },
      Placement {
        size: standard,
        position: Some(Point { x: 800, y: 0 }),
      },
      Placement {
        size: standard,
        position: Some(Point { x: 0, y: -480 }),
      },
      Placement {
        size: standard,
        position: Some(Point { x: 900, y: 0 }),
      },
    ]);
    assert_eq!(
      layout,
      [
        PlacedOutput {
          origin: Point { x: 0, y: 0 },
          conflict: None
        },
        PlacedOutput {
          origin: Point { x: -800, y: 0 },
          conflict: None
        },
        PlacedOutput {
          origin: Point { x: 800, y: 0 },
          conflict: None
        },
        PlacedOutput {
          origin: Point { x: 0, y: -480 },
          conflict: None
        },
        PlacedOutput {
          origin: Point { x: 1600, y: 0 },
          conflict: Some(PositionConflict::Overlap)
        },
      ]
    );
  }

  #[test]
  fn reservations_distinguish_touching_edges_from_an_interior_zero_width() {
    let standard = Size {
      width: 10,
      height: 10,
    };
    let line = Size {
      width: 0,
      height: 3,
    };
    let Ok(layout) = place_outputs(&[
      Placement {
        size: standard,
        position: Some(Point { x: 0, y: 0 }),
      },
      Placement {
        size: line,
        position: Some(Point { x: 0, y: 3 }),
      },
      Placement {
        size: line,
        position: Some(Point { x: 5, y: 3 }),
      },
      Placement {
        size: standard,
        position: Some(Point { x: 0, y: 10 }),
      },
      Placement {
        size: line,
        position: Some(Point { x: 5, y: 12 }),
      },
      Placement {
        size: standard,
        position: Some(Point { x: i32::MAX, y: 0 }),
      },
    ]);
    let conflicts: Vec<_> = layout.into_iter().map(|output| output.conflict).collect();

    assert_eq!(
      conflicts,
      [
        None,
        None,
        Some(PositionConflict::Overlap),
        None,
        Some(PositionConflict::Overlap),
        Some(PositionConflict::OutsideRange),
      ]
    );
  }

  #[test]
  fn mode_preferences_distinguish_fractional_refresh_and_resolution() {
    let size = Size {
      width: 1920,
      height: 1080,
    };
    let configured = ModePreference {
      size,
      refresh_millihertz: Some(59_940),
    };
    assert_eq!(configured.rank(size, 59_940), Ok(Some(0)));
    assert_eq!(configured.rank(size, 60_000), Ok(Some(60)));
    assert_eq!(configured.rank(size, 61_000), Ok(None));
    assert_eq!(
      configured.rank(
        Size {
          width: 1280,
          height: 720
        },
        59_940
      ),
      Ok(None)
    );
  }

  #[test]
  fn the_pointer_crosses_adjacent_outputs_and_stays_out_of_the_gap() {
    let outputs = [
      Rectangle {
        origin: Point { x: 0, y: 0 },
        size: Size {
          width: 800,
          height: 480,
        },
      },
      Rectangle {
        origin: Point { x: 800, y: 0 },
        size: Size {
          width: 640,
          height: 360,
        },
      },
    ];
    let crossing = Point { x: 830, y: 200 };
    let in_gap = Point { x: 820, y: 465 };

    assert_eq!(nearest_point(crossing, outputs), Ok(Some(crossing)));
    assert_eq!(
      nearest_point(in_gap, outputs),
      Ok(Some(Point { x: 799, y: 465 }))
    );
  }

  #[test]
  fn adjacent_logical_regions_share_a_pixel_edge() -> Result<(), InvalidScale> {
    let scale = DisplayScale::from_percent(125)?;
    let Ok(output) = OutputGeometry::scaled(
      Size {
        width: 800,
        height: 480,
      },
      scale,
    );
    assert_eq!(
      output.logical,
      Size {
        width: 640,
        height: 384
      }
    );
    let Ok(before) = output.pixel_region(Rectangle {
      origin: Point { x: -1, y: 1 },
      size: Size {
        width: 4,
        height: 4,
      },
    });
    let Ok(after) = output.pixel_region(Rectangle {
      origin: Point { x: 3, y: 1 },
      size: Size {
        width: 1,
        height: 4,
      },
    });

    assert_eq!(
      before,
      Some(Rectangle {
        origin: Point { x: 0, y: 1 },
        size: Size {
          width: 3,
          height: 5
        },
      })
    );
    assert_eq!(
      after,
      Some(Rectangle {
        origin: Point { x: 3, y: 1 },
        size: Size {
          width: 2,
          height: 5
        },
      })
    );

    Ok(())
  }
}
