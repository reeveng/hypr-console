use core::cmp::Ordering;

use console_core_never::Never;
use console_core_number_conversion::nearest_f32_from_f64;
use console_core_paths::{Scalar, ScalarProximity};

use crate::answers::PointOrder;
use crate::{FloatRectangle, IntersectAnswer, Point};

pub enum ClippedLine {
  Empty,
  Segment([Point; 2]),
  Bent([Point; 3]),
  Crossing([Point; 4]),
}

impl ClippedLine {
  pub fn points(&self) -> Result<&[Point], Never> {
    Ok(match self {
      Self::Empty => &[],
      Self::Segment(points) => points,
      Self::Bent(points) => points,
      Self::Crossing(points) => points,
    })
  }

  fn put_in_order(&mut self, order: PointOrder) -> Result<(), Never> {
    match (self, order) {
      (Self::Empty, _) | (_, PointOrder::Forward) => {}
      (Self::Segment(points), PointOrder::Reversed) => points.reverse(),
      (Self::Bent(points), PointOrder::Reversed) => points.reverse(),
      (Self::Crossing(points), PointOrder::Reversed) => points.reverse(),
    }

    Ok(())
  }
}

#[derive(Clone, Copy)]
struct Extent {
  low: Point,
  high: Point,
}

impl Extent {
  fn from_rect(rect: &FloatRectangle) -> Result<Self, Never> {
    let Ok(left) = rect.left();
    let Ok(top) = rect.top();
    let Ok(right) = rect.right();
    let Ok(bottom) = rect.bottom();

    Ok(Self {
      low: Point { x: left, y: top },
      high: Point {
        x: right,
        y: bottom,
      },
    })
  }

  fn relation(&self, inner: Self) -> Result<Relation, Never> {
    let mut relation = Relation::Covered;

    for (low, high, start, end) in [
      (self.low.x, self.high.x, inner.low.x, inner.high.x),
      (self.low.y, self.high.y, inner.low.y, inner.high.y),
    ] {
      match (low <= start, end <= high) {
        (true, true) => continue,
        _ => relation = Relation::Crosses,
      }

      match (end.partial_cmp(&low), high.partial_cmp(&start), end > start) {
        (Some(Ordering::Less), ..)
        | (_, Some(Ordering::Less), _)
        | (Some(Ordering::Equal), _, true)
        | (_, Some(Ordering::Equal), true) => return Ok(Relation::Outside),
        _ => {}
      }
    }

    Ok(relation)
  }
}

enum Relation {
  Covered,
  Outside,
  Crosses,
}

pub fn clip(src: &[Point; 2], clip: &FloatRectangle) -> Result<ClippedLine, Never> {
  let Ok(extent) = Extent::from_rect(clip);
  let [first, second] = *src;
  let Ok((upper, lower)) = clip_upper(first, second);

  match (
    lower.y.partial_cmp(&extent.low.y),
    upper.y.partial_cmp(&extent.high.y),
  ) {
    (Some(Ordering::Less | Ordering::Equal), _)
    | (_, Some(Ordering::Equal | Ordering::Greater)) => {
      return Ok(ClippedLine::Empty);
    }
    _ => {}
  }

  let Ok(trimmed) = between_rows(src, extent);
  let Ok((left, right, order)) = ordered_endpoints(trimmed, first.x.partial_cmp(&second.x));

  match (right.x <= extent.low.x, left.x >= extent.high.x) {
    (true, _) => return projected(trimmed, Column(extent.low.x)),
    (false, true) => return projected(trimmed, Column(extent.high.x)),
    (false, false) => {}
  }

  let Ok((entry, left_tail)) = clip_left_endpoint(extent, trimmed, left);
  let Ok((exit, right_tail)) = clip_right_endpoint(extent, trimmed, right);
  let Ok(mut clipped) = clip_left_tail(entry, left_tail, exit, right_tail);
  let Ok(()) = clipped.put_in_order(order);

  Ok(clipped)
}

fn clip_upper(first: Point, second: Point) -> Result<(Point, Point), Never> {
  Ok(match first.y.partial_cmp(&second.y) {
    Some(Ordering::Less) => (first, second),
    Some(Ordering::Equal | Ordering::Greater) | None => (second, first),
  })
}

fn ordered_endpoints(
  [first, second]: [Point; 2],
  direction: Option<Ordering>,
) -> Result<(Point, Point, PointOrder), Never> {
  Ok(match direction {
    Some(Ordering::Less) => (first, second, PointOrder::Forward),
    Some(Ordering::Equal | Ordering::Greater) | None => (second, first, PointOrder::Reversed),
  })
}

fn clip_left_endpoint(
  extent: Extent,
  trimmed: [Point; 2],
  left: Point,
) -> Result<(Point, Option<Point>), Never> {
  match ::core::cmp::PartialOrd::partial_cmp(&(left.x), &(extent.low.x)) {
    Some(::core::cmp::Ordering::Less) => limit_side(&trimmed, left, Column(extent.low.x)),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
      Ok((left, None))
    }
  }
}

fn clip_right_endpoint(
  extent: Extent,
  trimmed: [Point; 2],
  right: Point,
) -> Result<(Point, Option<Point>), Never> {
  match ::core::cmp::PartialOrd::partial_cmp(&(right.x), &(extent.high.x)) {
    Some(::core::cmp::Ordering::Greater) => limit_side(&trimmed, right, Column(extent.high.x)),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Ok((right, None)),
  }
}

fn clip_left_tail(
  entry: Point,
  left_tail: Option<Point>,
  exit: Point,
  right_tail: Option<Point>,
) -> Result<ClippedLine, Never> {
  Ok(match (left_tail, right_tail) {
    (None, None) => ClippedLine::Segment([entry, exit]),
    (Some(from), None) => ClippedLine::Bent([from, entry, exit]),
    (None, Some(to)) => ClippedLine::Bent([entry, exit, to]),
    (Some(from), Some(to)) => ClippedLine::Crossing([from, entry, exit, to]),
  })
}

fn projected(points: [Point; 2], Column(x): Column) -> Result<ClippedLine, Never> {
  Ok(ClippedLine::Segment(
    points.map(|point| Point { x, ..point }),
  ))
}

fn limit_side(
  src: &[Point; 2],
  endpoint: Point,
  boundary: Column,
) -> Result<(Point, Option<Point>), Never> {
  let [first, second] = *src;
  let Ok(crossing) = cross_column(src, boundary);
  let Ok(y) = pin(crossing.y, [first.y, second.y]);

  Ok((
    Point { y, ..crossing },
    Some(Point {
      x: crossing.x,
      y: endpoint.y,
    }),
  ))
}

pub fn intersect(
  src: &[Point; 2],
  clip: &FloatRectangle,
  dst: &mut [Point; 2],
) -> Result<IntersectAnswer, Never> {
  let [first, second] = *src;
  let Ok(extent) = Extent::from_rect(clip);
  let Ok(bounds) = FloatRectangle::from_ltrb(
    first.x.min(second.x),
    first.y.min(second.y),
    first.x.max(second.x),
    first.y.max(second.y),
  );

  match bounds {
    Some(candidate) => {
      let Ok(inner) = Extent::from_rect(&candidate);
      let Ok(relation) = extent.relation(inner);

      match relation {
        Relation::Covered => {
          *dst = *src;
          return Ok(IntersectAnswer::Yes);
        }
        Relation::Outside => return Ok(IntersectAnswer::No),
        Relation::Crosses => {}
      }
    }
    None => {}
  }

  let Ok(trimmed) = between_rows(src, extent);
  let [before, after] = trimmed;
  let direction = before.x.partial_cmp(&after.x);
  let Ok((left, right, order)) = ordered_endpoints(trimmed, direction);
  let on_edge = matches!(
    (
      direction,
      (extent.low.x..=extent.high.x).contains(&before.x)
    ),
    (Some(Ordering::Equal), true)
  );

  match (on_edge, right.x <= extent.low.x, left.x >= extent.high.x) {
    (false, true, _) | (false, _, true) => return Ok(IntersectAnswer::No),
    _ => {}
  }

  let Ok((entry, exit)) = intersect_exit(src, extent, left, right);

  intersect_with_exit(dst, order, entry, exit)
}

fn intersect_exit(
  src: &[Point; 2],
  extent: Extent,
  left: Point,
  right: Point,
) -> Result<(Point, Point), Never> {
  let Ok(entry) = match ::core::cmp::PartialOrd::partial_cmp(&(left.x), &(extent.low.x)) {
    Some(::core::cmp::Ordering::Less) => cross_column(src, Column(extent.low.x)),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Ok(left),
  };
  let Ok(exit) = match ::core::cmp::PartialOrd::partial_cmp(&(right.x), &(extent.high.x)) {
    Some(::core::cmp::Ordering::Greater) => cross_column(src, Column(extent.high.x)),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Ok(right),
  };
  Ok((entry, exit))
}

fn intersect_with_exit(
  dst: &mut [Point; 2],
  order: PointOrder,
  entry: Point,
  exit: Point,
) -> Result<IntersectAnswer, Never> {
  *dst = match order {
    PointOrder::Forward => [entry, exit],
    PointOrder::Reversed => [exit, entry],
  };

  Ok(IntersectAnswer::Yes)
}

fn between_rows(src: &[Point; 2], extent: Extent) -> Result<[Point; 2], Never> {
  let [first, second] = *src;
  let (upper, lower, order) = match first.y.partial_cmp(&second.y) {
    Some(Ordering::Less) => (first, second, PointOrder::Forward),
    Some(Ordering::Equal | Ordering::Greater) | None => (second, first, PointOrder::Reversed),
  };
  let Ok(upper_2) = match ::core::cmp::PartialOrd::partial_cmp(&(upper.y), &(extent.low.y)) {
    Some(::core::cmp::Ordering::Less) => cross_row(src, Row(extent.low.y)),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Ok(upper),
  };
  between_rows_with_upper(src, extent, lower, order, upper_2)
}

fn between_rows_with_upper(
  src: &[Point; 2],
  extent: Extent,
  lower: Point,
  order: PointOrder,
  upper_2: Point,
) -> Result<[Point; 2], Never> {
  let Ok(lower_2) = match ::core::cmp::PartialOrd::partial_cmp(&(lower.y), &(extent.high.y)) {
    Some(::core::cmp::Ordering::Greater) => cross_row(src, Row(extent.high.y)),
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Ok(lower),
  };

  Ok(match order {
    PointOrder::Forward => [upper_2, lower_2],
    PointOrder::Reversed => [lower_2, upper_2],
  })
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped value is a vertical position in path coordinate units"
  )
)]
#[derive(Clone, Copy)]
pub(crate) struct Row(pub(crate) f32);

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped value is a horizontal position in path coordinate units"
  )
)]
#[derive(Clone, Copy)]
pub(crate) struct Column(pub(crate) f32);

fn cross_row(src: &[Point; 2], Row(y): Row) -> Result<Point, Never> {
  let [start, end] = *src;
  let x = match (end.y - start.y).is_nearly_zero() {
    ScalarProximity::WithinTolerance => start.x.ave(end.x),
    ScalarProximity::OutsideTolerance => {
      let start_x = f64::from(start.x);
      let end_x = f64::from(end.x);
      let start_y = f64::from(start.y);
      let end_y = f64::from(end.y);
      let crossing = start_x + (f64::from(y) - start_y) * (end_x - start_x) / (end_y - start_y);
      let Ok(clamped) = pin(crossing, [start_x, end_x]);
      let Ok(rounded) = nearest_f32_from_f64(clamped);

      rounded
    }
  };

  Ok(Point { x, y })
}

fn cross_column(src: &[Point; 2], Column(x): Column) -> Result<Point, Never> {
  let [start, end] = *src;
  let y = match (end.x - start.x).is_nearly_zero() {
    ScalarProximity::WithinTolerance => start.y.ave(end.y),
    ScalarProximity::OutsideTolerance => {
      let start_x = f64::from(start.x);
      let end_x = f64::from(end.x);
      let start_y = f64::from(start.y);
      let end_y = f64::from(end.y);
      let crossing = start_y + (f64::from(x) - start_x) * (end_y - start_y) / (end_x - start_x);
      let Ok(rounded) = nearest_f32_from_f64(crossing);

      rounded
    }
  };

  Ok(Point { x, y })
}

fn pin<T: Copy + PartialOrd>(value: T, [first, second]: [T; 2]) -> Result<T, Never> {
  let (lower, upper) = match second.partial_cmp(&first) {
    Some(Ordering::Less) => (second, first),
    Some(Ordering::Equal | Ordering::Greater) | None => (first, second),
  };

  Ok(
    match (value.partial_cmp(&lower), value.partial_cmp(&upper)) {
      (Some(Ordering::Less), _) => lower,
      (_, Some(Ordering::Greater)) => upper,
      (
        Some(Ordering::Equal | Ordering::Greater) | None,
        Some(Ordering::Equal | Ordering::Less) | None,
      ) => value,
    },
  )
}

#[cfg(test)]
mod tests {
  use super::{FloatRectangle, IntersectAnswer, Point, intersect};

  #[test]
  fn a_line_on_the_clip_edge_is_visible_but_a_span_that_only_touches_it_is_not()
  -> Result<(), &'static str> {
    let Ok(rectangle) = FloatRectangle::from_ltrb(0.0, 0.0, 8.0, 8.0);
    let clip = rectangle.ok_or("invalid clip rectangle")?;

    for (edge, outside) in [(0.0, -1.0), (8.0, 9.0)] {
      let on_edge = [Point { x: edge, y: 1.0 }, Point { x: edge, y: 7.0 }];
      let touching = [Point { x: outside, y: 1.0 }, Point { x: edge, y: 7.0 }];
      let mut dst = touching;
      let Ok(visible) = intersect(&on_edge, &clip, &mut dst);
      assert_eq!(visible, IntersectAnswer::Yes);
      assert_eq!(dst, on_edge);

      let Ok(hidden) = intersect(&touching, &clip, &mut dst);
      assert_eq!(hidden, IntersectAnswer::No);
    }

    Ok(())
  }
}
