use console_core_arithmetic::WithinLimitsAdd;
use console_core_curve_geometry::bezier;

use core::cmp::Ordering;
use core::num::FpCategory;

use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index, nearest_f32_from_f64};
use console_core_paths::path_geometry::valid_unit_divide;
use console_core_paths::{NormalizedF32, NormalizedF32Exclusive, Point, StrictNum};

use crate::line_clipper::{Column, Row};
use crate::path64::{
  axis::{AxisIntercept, SearchAxis},
  cubic64::Cubic64,
  line_cubic_intersections,
};

#[cfg(all(not(feature = "std"), feature = "no-std-float"))]
use console_core_paths::NoStdFloat;

pub use console_core_paths::path_geometry::{
  CubicCoeff, QuadCoeff, chop_cubic_at2, chop_quad_at, find_cubic_max_curvature,
  find_unit_quad_roots, new_t_values,
};

pub(crate) struct AxisOffset<T>(pub(crate) T);

#[derive(Clone, Copy)]
pub enum Boundary {
  Vertical(Column),
  Horizontal(Row),
}

impl Boundary {
  pub fn position(self) -> Result<f32, Never> {
    Ok(match self {
      Self::Vertical(Column(x)) => x,
      Self::Horizontal(Row(y)) => y,
    })
  }

  pub fn coordinate(self, point: Point) -> Result<f32, Never> {
    Ok(match self {
      Self::Vertical(_) => point.x,
      Self::Horizontal(_) => point.y,
    })
  }
}

pub fn chop_quad_at_x_extrema(src: &[Point; 3], dst: &mut [Point; 5]) -> Result<u8, Never> {
  chop_quad_at_extrema(src, dst, |point| &mut point.x)
}

pub fn chop_quad_at_y_extrema(src: &[Point; 3], dst: &mut [Point; 5]) -> Result<u8, Never> {
  chop_quad_at_extrema(src, dst, |point| &mut point.y)
}

fn chop_quad_at_extrema(
  src: &[Point; 3],
  dst: &mut [Point; 5],
  coordinate: impl Fn(&mut Point) -> &mut f32,
) -> Result<u8, Never> {
  let [mut first, mut control, mut last] = *src;
  let a = *coordinate(&mut first);
  let b = *coordinate(&mut control);
  let c = *coordinate(&mut last);
  let Ok(turn) = quadratic_turn([a, b, c]);

  match turn {
    QuadraticTurn::Split(t) => {
      let Ok(()) = chop_quad_at(src, t, dst);
      let [_, before, extremum, after, _] = dst;
      let value = *coordinate(extremum);
      *coordinate(before) = value;
      *coordinate(after) = value;

      return Ok(1);
    }
    QuadraticTurn::Clamp(value) => *coordinate(&mut control) = value,
    QuadraticTurn::Monotone => {}
  }

  let [start, handle, end, ..] = dst;
  *start = first;
  *handle = control;
  *end = last;

  Ok(0)
}

enum QuadraticTurn {
  Split(NormalizedF32Exclusive),
  Clamp(f32),
  Monotone,
}

fn quadratic_turn([a, b, c]: [f32; 3]) -> Result<QuadraticTurn, Never> {
  let ab = a - b;
  let bc = match ::core::cmp::PartialOrd::partial_cmp(&(ab), &(0.0)) {
    Some(::core::cmp::Ordering::Less) => -(b - c),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => b - c,
  };

  match (ab.classify(), bc.partial_cmp(&0.0)) {
    (FpCategory::Zero, _) | (_, Some(Ordering::Less)) => split_or_clamp([a, b, c]),
    _ => Ok(QuadraticTurn::Monotone),
  }
}

fn split_or_clamp([a, b, c]: [f32; 3]) -> Result<QuadraticTurn, Never> {
  let Ok([numerator, denominator]) = bezier::quadratic_extremum([a, b, c]);
  let Ok(parameter) = valid_unit_divide(numerator, denominator);

  Ok(match parameter {
    Some(t) => QuadraticTurn::Split(t),
    None => QuadraticTurn::Clamp(match (a - b).abs().partial_cmp(&(b - c).abs()) {
      Some(Ordering::Less) => a,
      Some(Ordering::Equal | Ordering::Greater) | None => c,
    }),
  })
}

pub fn chop_cubic_at_x_extrema(src: &[Point; 4], dst: &mut [Point; 10]) -> Result<u8, Never> {
  chop_cubic_at_extrema(src, dst, |point| &mut point.x)
}

pub fn chop_cubic_at_y_extrema(src: &[Point; 4], dst: &mut [Point; 10]) -> Result<u8, Never> {
  chop_cubic_at_extrema(src, dst, |point| &mut point.y)
}

fn chop_cubic_at_extrema(
  src: &[Point; 4],
  dst: &mut [Point; 10],
  coordinate: impl Fn(&mut Point) -> &mut f32,
) -> Result<u8, Never> {
  let axis = src.map(|mut point| *coordinate(&mut point));
  let Ok([na, nb, nc]) = bezier::cubic_derivative_coefficients(axis, 2.0, 3.0);
  let Ok(mut roots) = new_t_values();
  let Ok(raw_count) = find_unit_quad_roots(na, nb, nc, &mut roots).and_then(fixed_index);
  let [first_root, second_root, _] = roots;
  let both = [first_root, second_root];
  let (parameters, count): (&[NormalizedF32Exclusive], u8) = match raw_count {
    0 => (&[], 0),
    1 => (core::slice::from_ref(&first_root), 1),
    _ => (both.as_slice(), 2),
  };
  let Ok(()) = chop_cubic_at(src, parameters, dst);
  align_extrema(dst, count, coordinate)
}

fn align_extrema(
  dst: &mut [Point; 10],
  count: u8,
  coordinate: impl Fn(&mut Point) -> &mut f32,
) -> Result<u8, Never> {
  let [
    _,
    _,
    before,
    pivot,
    after,
    before_second,
    pivot_second,
    after_second,
    _,
    _,
  ] = dst;

  match count {
    0 => {}
    _ => {
      let value = *coordinate(pivot);
      *coordinate(before) = value;
      *coordinate(after) = value;
    }
  }

  match count {
    2 => {
      let value = *coordinate(pivot_second);
      *coordinate(before_second) = value;
      *coordinate(after_second) = value;
    }
    _ => {}
  }

  Ok(count)
}

fn chop_cubic_at(
  source: &[Point; 4],
  parameters: &[NormalizedF32Exclusive],
  remaining: &mut [Point],
) -> Result<(), Never> {
  let (first, subsequent) = match parameters.split_first() {
    Some(split) => split,
    None => {
      let Ok(()) = chop_cubic_at_first_chunk_mut(source, remaining);

      return Ok(());
    }
  };

  chop_pieces(*source, *first, subsequent, remaining)
}

fn chop_pieces(
  mut piece: [Point; 4],
  first: NormalizedF32Exclusive,
  subsequent: &[NormalizedF32Exclusive],
  mut remaining: &mut [Point],
) -> Result<(), Never> {
  let mut previous = first;
  let mut local = first;

  for next in subsequent.iter().copied() {
    let Ok(output) = split_piece(piece, local, remaining);
    let (tail, rest) = match output {
      Some(split) => split,
      None => return Ok(()),
    };
    let [_, _, _, end] = rest;
    let Ok(before) = previous.get();
    let Ok(after) = next.get();
    let Ok(relative) = valid_unit_divide(after - before, 1.0 - before);

    match relative {
      Some(value) => {
        remaining = tail;
        previous = next;
        local = value;
        piece = rest;
      }
      None => {
        let Ok(()) = chop_cubic_at_for_parameter(end, tail);

        return Ok(());
      }
    }
  }

  let Ok(_) = split_piece(piece, local, remaining);
  Ok(())
}

fn split_piece(
  piece: [Point; 4],
  local: NormalizedF32Exclusive,
  remaining: &mut [Point],
) -> Result<Option<(&mut [Point], [Point; 4])>, Never> {
  let output = match remaining.first_chunk_mut::<7>() {
    Some(split) => split,
    None => return Ok(None),
  };
  let Ok(()) = chop_cubic_at2(&piece, local, output);
  let [_, _, _, cross, first_handle, second_handle, end] = *output;

  Ok(
    remaining
      .split_at_mut_checked(3)
      .map(|(_, tail)| (tail, [cross, first_handle, second_handle, end])),
  )
}

fn chop_cubic_at_first_chunk_mut(
  source: &[Point; 4],
  remaining: &mut [Point],
) -> Result<(), Never> {
  match remaining.first_chunk_mut::<4>() {
    Some(cubic) => *cubic = *source,
    None => {}
  }

  Ok(())
}

fn chop_cubic_at_for_parameter(end: Point, tail: &mut [Point]) -> Result<(), Never> {
  match tail {
    [_, _, _, _, rest_first, rest_second, rest_end, ..] => {
      *rest_first = end;
      *rest_second = end;
      *rest_end = end;
    }
    _ => {}
  }

  Ok(())
}

pub fn chop_cubic_at_max_curvature(src: &[Point; 4], dst: &mut [Point; 13]) -> Result<u8, Never> {
  let mut roots = [NormalizedF32::ZERO; 3];
  let Ok(candidates) = find_cubic_max_curvature(src, &mut roots);
  let mut parameters = [NormalizedF32Exclusive::ANY; 3];
  let mut available = parameters.iter_mut();
  let Ok(count) = prepare_root(candidates, &mut available);

  let Ok(length) = index(count);
  let parts = match parameters.get(..length) {
    Some(occupied) => occupied,
    None => &[],
  };
  let Ok(()) = chop_cubic_at(src, parts, dst);

  Ok(count.within_limits_add(1))
}

fn prepare_root(
  candidates: &[NormalizedF32],
  available: &mut core::slice::IterMut<'_, NormalizedF32Exclusive>,
) -> Result<u8, Never> {
  let mut count = 0u8;

  for root in candidates {
    let value = root.get();

    match (value.partial_cmp(&0.0), value.partial_cmp(&1.0)) {
      (Some(Ordering::Greater), Some(Ordering::Less)) => {
        let Ok(parameter) = NormalizedF32Exclusive::new_bounded(value);

        match available.next() {
          Some(output) => {
            *output = parameter;
            count = count.within_limits_add(1);
          }
          None => break,
        }
      }
      _ => {}
    }
  }

  Ok(count)
}

pub fn chop_mono_cubic(
  src: &[Point; 4],
  boundary: Boundary,
  dst: &mut [Point; 7],
) -> Result<crate::CubicDchopAtInterceptAnswer, Never> {
  let coordinates = src.map(|point| {
    let Ok(converted) = console_core_geometry::Point::from(point).map(f64::from);

    converted
  });
  let Ok(cubic) = Cubic64::new(coordinates);
  let intercept = match boundary {
    Boundary::Vertical(Column(x)) => AxisIntercept {
      axis: SearchAxis::X,
      position: f64::from(x),
    },
    Boundary::Horizontal(Row(y)) => AxisIntercept {
      axis: SearchAxis::Y,
      position: f64::from(y),
    },
  };
  let Ok(roots) = line_cubic_intersections::intersect(&cubic, intercept);
  let parameter = match roots.first() {
    Some(root) => *root,
    None => return Ok(crate::CubicDchopAtInterceptAnswer::No),
  };
  let Ok(pair) = cubic.chop_at(parameter);

  for (output, point) in dst.iter_mut().zip(pair) {
    let Ok(x) = nearest_f32_from_f64(point.x);
    let Ok(y) = nearest_f32_from_f64(point.y);
    *output = Point { x, y };
  }

  Ok(crate::CubicDchopAtInterceptAnswer::Yes)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn clipping_a_cubic_on_either_axis_preserves_both_coordinates() {
    let src = [
      Point { x: 0.0, y: -4.0 },
      Point { x: 2.0, y: 0.0 },
      Point { x: 4.0, y: 4.0 },
      Point { x: 6.0, y: 8.0 },
    ];
    let expected = [
      Point { x: 0.0, y: -4.0 },
      Point { x: 1.0, y: -2.0 },
      Point { x: 2.0, y: 0.0 },
      Point { x: 3.0, y: 2.0 },
      Point { x: 4.0, y: 4.0 },
      Point { x: 5.0, y: 6.0 },
      Point { x: 6.0, y: 8.0 },
    ];

    for boundary in [
      Boundary::Vertical(Column(3.0)),
      Boundary::Horizontal(Row(2.0)),
    ] {
      let mut split = [Point::default(); 7];
      assert_eq!(
        chop_mono_cubic(&src, boundary, &mut split),
        Ok(crate::CubicDchopAtInterceptAnswer::Yes)
      );
      assert_eq!(split, expected);
    }
  }

  #[test]
  fn chop_cubic_at_y_extrema_1() {
    let src = [
      Point { x: 10.0, y: 20.0 },
      Point { x: 67.0, y: 437.0 },
      Point { x: 298.0, y: 213.0 },
      Point { x: 401.0, y: 214.0 },
    ];

    let mut dst = [Point { x: 0.0, y: 0.0 }; 10];
    assert_eq!(chop_cubic_at_y_extrema(&src, &mut dst), Ok(2));
    assert_eq!(
      dst,
      [
        Point { x: 10.0, y: 20.0 },
        Point {
          x: 37.508274,
          y: 221.24475
        },
        Point {
          x: 105.541855,
          y: 273.19803
        },
        Point {
          x: 180.15599,
          y: 273.19803
        },
        Point {
          x: 259.80502,
          y: 273.19803
        },
        Point {
          x: 346.9527,
          y: 213.99666
        },
        Point {
          x: 400.30844,
          y: 213.99666
        },
        Point {
          x: 400.53958,
          y: 213.99666
        },
        Point {
          x: 400.7701,
          y: 213.99777
        },
        Point { x: 401.0, y: 214.0 },
      ]
    );
  }
}
