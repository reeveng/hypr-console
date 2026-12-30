use console_core_computer_concepts::Equality;
use console_core_curve_geometry::bezier;
use console_core_fixed_capacity_vectors::FixedVec;
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_paths::ScalarProximity;
use core::cmp::Ordering;
use core::f64::consts::PI;
use core::num::FpCategory;

use super::axis::{AxisIntercept, SearchAxis};
use super::quad64::{self, Parameters, RealRoot, RealRoots};
use super::{BoundsCheck, CubeRootArgument, Parameter, Scalar64, cube_root};
use crate::path_geometry::AxisOffset;

#[cfg(all(not(feature = "std"), feature = "no-std-float"))]
use console_core_paths::NoStdFloat;

pub struct Cubic64 {
  points: [Point<f64>; 4],
}

impl Cubic64 {
  pub fn new(points: [Point<f64>; 4]) -> Result<Self, Never> {
    Ok(Self { points })
  }

  pub fn axis_coordinates(&self, axis: SearchAxis) -> Result<[f64; 4], Never> {
    Ok(self.points.map(|point| {
      let Ok(value) = axis.coordinate(point);

      value
    }))
  }

  pub fn point_at(&self, Parameter(t): Parameter) -> Result<Point<f64>, Never> {
    let [start, _, _, end] = self.points;

    match (t.classify(), t.to_bits() == 1.0_f64.to_bits()) {
      (FpCategory::Zero, _) => return Ok(start),
      (_, true) => return Ok(end),
      _ => {}
    }

    bezier::evaluate_cubic_bernstein(self.points, bezier::Parameter(t))
  }

  pub fn search_roots(&self, intercept: AxisIntercept) -> Result<Parameters, Never> {
    let Ok(axis) = self.axis_coordinates(intercept.axis);
    let Ok(coefficients) = bezier::cubic_derivative_coefficients(axis, 2.0, 3.0);
    let Ok(extrema) = quad64::roots_valid_t(coefficients);
    let Ok(inflections) = self.inflections();
    let mut samples = FixedVec::<Parameter, 6>::new();
    samples.extend(extrema);
    samples.extend(inflections);
    samples.push(Parameter(0.0));
    let Ok(mut roots) = Self::search_roots_sort_by(&mut samples);

    for &[min, max] in samples.array_windows::<2>() {
      let Ok(candidate) = self.search_interval([min, max], intercept);

      match candidate {
        Some(root) => match roots.try_push(root) {
          Ok(()) => {}
          Err(_too_many_roots) => return Ok(Parameters::new()),
        },
        None => {}
      }
    }

    Ok(roots)
  }

  fn search_interval(
    &self,
    [min, max]: [Parameter; 2],
    intercept: AxisIntercept,
  ) -> Result<Option<Parameter>, Never> {
    match min.0.partial_cmp(&max.0) {
      Some(Ordering::Equal) => Ok(None),
      Some(Ordering::Less | Ordering::Greater) | None => {
        self.binary_search([min, max], intercept)
      }
    }
  }

  fn search_roots_sort_by(
    samples: &mut FixedVec<Parameter, 6>,
  ) -> Result<FixedVec<Parameter, 3>, Never> {
    samples.sort_by(|left, right| match left.0.partial_cmp(&right.0) {
      Some(order) => order,
      None => Ordering::Equal,
    });
    samples.push(Parameter(1.0));

    Ok(Parameters::new())
  }

  fn inflections(&self) -> Result<Parameters, Never> {
    let Ok(x) = self.axis_coordinates(SearchAxis::X);
    let Ok(y) = self.axis_coordinates(SearchAxis::Y);
    let Ok(coefficients) = bezier::cubic_inflection_coefficients(x, y, 2.0, 3.0);
    quad64::roots_valid_t(coefficients)
  }

  #[doc = "The parameter step is halved each iteration until it reaches f64 precision."]
  fn binary_search(
    &self,
    [Parameter(min), Parameter(max)]: [Parameter; 2],
    intercept: AxisIntercept,
  ) -> Result<Option<Parameter>, Never> {
    let mut t = (min + max) / 2.0;
    let mut step = (t - min) / 2.0;

    let Ok(mut point) = self.point_at(Parameter(t));
    let Ok(position) = intercept.axis.coordinate(point);
    let mut distance = position - intercept.position;

    for _ in 0..1076 {
      let Ok(next) = self.choose_move(
        [
          Parameter(min.max(t - step)),
          Parameter(t + step),
          Parameter(max),
        ],
        intercept,
        point,
        AxisOffset(distance),
      );
      step /= 2.0;

      let Ok(progress) = self.apply_move(next, intercept);

      match progress {
        SearchProgress::ReduceStep => continue,
        SearchProgress::Finished(root) => return Ok(root),
        SearchProgress::Sample(parameter, sample, AxisOffset(offset)) => {
          t = parameter.0;
          point = sample;
          distance = offset;
        }
      }
    }

    Ok(None)
  }

  fn apply_move(
    &self,
    next: SearchMove,
    intercept: AxisIntercept,
  ) -> Result<SearchProgress, Never> {
    let parameter = match next {
      SearchMove::Use(value) => value,
      SearchMove::ReduceStep => return Ok(SearchProgress::ReduceStep),
      SearchMove::Unreachable => return Ok(SearchProgress::Finished(None)),
    };
    let Ok(sample) = self.point_at(parameter);
    let Ok(position) = intercept.axis.coordinate(sample);
    Ok(match position.approximately_equal(intercept.position) {
      ScalarProximity::WithinTolerance => SearchProgress::Finished(Some(parameter)),
      ScalarProximity::OutsideTolerance => {
        SearchProgress::Sample(parameter, sample, AxisOffset(position - intercept.position))
      }
    })
  }

  fn choose_move(
    &self,
    [previous, next, max]: [Parameter; 3],
    intercept: AxisIntercept,
    point: Point<f64>,
    AxisOffset(distance): AxisOffset<f64>,
  ) -> Result<SearchMove, Never> {
    let Ok(earlier) = self.point_at(previous);

    let Ok(proximity) = proximity([earlier, point]);

    match proximity {
      ScalarProximity::WithinTolerance => return Ok(SearchMove::Unreachable),
      ScalarProximity::OutsideTolerance => {}
    }

    let Ok(earlier_position) = intercept.axis.coordinate(earlier);
    let earlier_distance = earlier_position - intercept.position;

    match (
      distance.partial_cmp(&0.0),
      distance.partial_cmp(&earlier_distance),
    ) {
      (Some(Ordering::Greater), Some(Ordering::Greater))
      | (Some(Ordering::Less | Ordering::Equal) | None, Some(Ordering::Less)) => {
        Ok(SearchMove::Use(previous))
      }
      _ => self.try_later([next, max], point, intercept, AxisOffset(distance)),
    }
  }

  fn try_later(
    &self,
    [next, max]: [Parameter; 2],
    current: Point<f64>,
    intercept: AxisIntercept,
    AxisOffset(distance): AxisOffset<f64>,
  ) -> Result<SearchMove, Never> {
    match ::core::cmp::PartialOrd::partial_cmp(&(next.0), &(max.0)) {
      Some(::core::cmp::Ordering::Greater) => return Ok(SearchMove::Unreachable),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    let Ok(later) = self.point_at(next);

    let Ok(proximity) = proximity([later, current]);

    match proximity {
      ScalarProximity::WithinTolerance => return Ok(SearchMove::Unreachable),
      ScalarProximity::OutsideTolerance => {}
    }

    let Ok(position) = intercept.axis.coordinate(later);
    let later_distance = position - intercept.position;
    Self::later_move(next, [distance, later_distance])
  }

  fn later_move(
    next: Parameter,
    [distance, later_distance]: [f64; 2],
  ) -> Result<SearchMove, Never> {
    Ok(
      match (
        distance.partial_cmp(&0.0),
        distance.partial_cmp(&later_distance),
      ) {
        (Some(Ordering::Greater), Some(Ordering::Less | Ordering::Equal))
        | (
          Some(Ordering::Less | Ordering::Equal) | None,
          Some(Ordering::Greater | Ordering::Equal),
        ) => SearchMove::ReduceStep,
        _ => SearchMove::Use(next),
      },
    )
  }

  pub fn chop_at(&self, parameter: Parameter) -> Result<[Point<f64>; 7], Never> {
    let Ok(x) = self.axis_coordinates(SearchAxis::X);
    let Ok(y) = self.axis_coordinates(SearchAxis::Y);
    let Ok(columns) = split_coordinates(x, parameter);
    let Ok(rows) = split_coordinates(y, parameter);
    let mut points = [Point::default(); 7];

    for (point, (column, row)) in points.iter_mut().zip(columns.into_iter().zip(rows)) {
      *point = Point { x: column, y: row };
    }

    Ok(points)
  }
}

fn proximity([first, second]: [Point<f64>; 2]) -> Result<ScalarProximity, Never> {
  Ok(match first.x.approximately_equal_half(second.x) {
    ScalarProximity::WithinTolerance => first.y.approximately_equal_half(second.y),
    ScalarProximity::OutsideTolerance => ScalarProximity::OutsideTolerance,
  })
}

enum SearchProgress {
  ReduceStep,
  Finished(Option<Parameter>),
  Sample(Parameter, Point<f64>, AxisOffset<f64>),
}

enum SearchMove {
  Use(Parameter),
  ReduceStep,
  Unreachable,
}

fn split_coordinates(points: [f64; 4], Parameter(t): Parameter) -> Result<[f64; 7], Never> {
  match Equality::from(t.to_bits() == 0.5_f64.to_bits()) {
    Equality::Equal => bezier::split_cubic_in_half(points),
    Equality::Unequal => bezier::split_cubic(points, |left, right| left + (right - left) * t),
  }
}

pub(super) fn unit_roots(coefficients: [f64; 4]) -> Result<Parameters, Never> {
  let Ok(candidates) = roots_real(coefficients);
  let Ok(mut roots) = quad64::unit_parameters(&candidates);

  for &RealRoot(value) in &candidates {
    let Ok(endpoint) = nearby_endpoint(RealRoot(value));

    match endpoint {
      Some(parameter) => {
        let Ok(()) = quad64::add_parameter(&mut roots, parameter);
      }
      None => {}
    }
  }

  Ok(roots)
}

fn nearby_endpoint(RealRoot(value): RealRoot) -> Result<Option<Parameter>, Never> {
  let (bounds, endpoint) = match (
    value.approximately_one_or_less(),
    value.approximately_zero_or_more(),
  ) {
    (BoundsCheck::Outside, _) => ([1.0, 1.00005], Parameter(1.0)),
    (_, BoundsCheck::Outside) => ([-0.00005, 0.0], Parameter(0.0)),
    (BoundsCheck::Within, BoundsCheck::Within) => return Ok(None),
  };
  Ok(match value.between(bounds) {
    BoundsCheck::Within => Some(endpoint),
    BoundsCheck::Outside => None,
  })
}

fn roots_real([a, b, c, d]: [f64; 4]) -> Result<RealRoots, Never> {
  let leading = [
    a.approximately_zero(),
    a.approximately_zero_when_compared_to(b),
    a.approximately_zero_when_compared_to(c),
    a.approximately_zero_when_compared_to(d),
  ];

  match leading {
    [
      ScalarProximity::WithinTolerance,
      ScalarProximity::WithinTolerance,
      ScalarProximity::WithinTolerance,
      ScalarProximity::WithinTolerance,
    ] => {
      return quad64::roots_real([b, c, d]);
    }
    _ => {}
  }

  let constant = [a, b, c].map(|coefficient| d.approximately_zero_when_compared_to(coefficient));

  match constant {
    [
      ScalarProximity::WithinTolerance,
      ScalarProximity::WithinTolerance,
      ScalarProximity::WithinTolerance,
    ] => {
      let Ok(mut roots) = quad64::roots_real([a, b, c]);
      let Ok(()) = roots_real_already_present(&mut roots);

      return Ok(roots);
    }
    _ => {}
  }

  solve_cubic([a, b, c, d])
}

fn solve_cubic([a, b, c, d]: [f64; 4]) -> Result<RealRoots, Never> {
  match (a + b + c + d).approximately_zero() {
    ScalarProximity::WithinTolerance => {
      let Ok(mut roots) = quad64::roots_real([a, a + b, -d]);
      let Ok(()) = push_distinct(&mut roots, RealRoot(1.0));

      Ok(roots)
    }
    ScalarProximity::OutsideTolerance => {
      let inv_a = 1.0 / a;

      solve_normalized([b * inv_a, c * inv_a, d * inv_a])
    }
  }
}

fn roots_real_already_present(roots: &mut FixedVec<RealRoot, 3>) -> Result<(), Never> {
  let already_present = roots
    .iter()
    .any(|root| root.0.approximately_zero() == ScalarProximity::WithinTolerance);

  match ScalarProximity::from(already_present) {
    ScalarProximity::WithinTolerance => {}
    ScalarProximity::OutsideTolerance => roots.push(RealRoot(0.0)),
  }

  Ok(())
}

fn solve_normalized([a, b, c]: [f64; 3]) -> Result<RealRoots, Never> {
  let a2 = a * a;
  let q = (a2 - b * 3.0) / 9.0;
  let r = (2.0 * a2 * a - 9.0 * a * b + 27.0 * c) / 54.0;
  let q3 = q * q * q;
  let discriminant = r * r - q3;
  let adiv3 = a / 3.0;
  let mut roots = RealRoots::new();

  match ::core::cmp::PartialOrd::partial_cmp(&(discriminant), &(0.0)) {
    Some(::core::cmp::Ordering::Less) => {
      let theta = (r / q3.sqrt()).bound(-1.0, 1.0).acos();
      let scale = -2.0 * q.sqrt();
      roots.push(RealRoot(scale * (theta / 3.0).cos() - adiv3));
      let Ok(()) = push_distinct(
        &mut roots,
        RealRoot(scale * ((theta + 2.0 * PI) / 3.0).cos() - adiv3),
      );
      let Ok(()) = push_distinct(
        &mut roots,
        RealRoot(scale * ((theta - 2.0 * PI) / 3.0).cos() - adiv3),
      );
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
      let Ok(RealRoot(signed)) = signed_radical([r, q, discriminant]);
      let first = signed - adiv3;
      roots.push(RealRoot(first));

      match first.almost_dequal_ulps(q3) {
        ScalarProximity::WithinTolerance => {
          let Ok(()) = push_distinct(&mut roots, RealRoot(-signed / 2.0 - adiv3));
        }
        ScalarProximity::OutsideTolerance => {}
      }
    }
  }

  Ok(roots)
}

fn signed_radical([r, q, discriminant]: [f64; 3]) -> Result<RealRoot, Never> {
  let Ok(root) = cube_root(CubeRootArgument(r.abs() + discriminant.sqrt()));
  let mut signed = match ::core::cmp::PartialOrd::partial_cmp(&(r), &(0.0)) {
    Some(::core::cmp::Ordering::Greater) => -root,
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => root,
  };

  match signed.classify() {
    FpCategory::Zero => {}
    FpCategory::Nan | FpCategory::Infinite | FpCategory::Subnormal | FpCategory::Normal => {
      signed += q / signed;
    }
  }

  Ok(RealRoot(signed))
}

fn push_distinct(roots: &mut RealRoots, candidate: RealRoot) -> Result<(), Never> {
  let duplicate = roots
    .iter()
    .any(|root| root.0.almost_dequal_ulps(candidate.0) == ScalarProximity::WithinTolerance);

  match ScalarProximity::from(duplicate) {
    ScalarProximity::WithinTolerance => {}
    ScalarProximity::OutsideTolerance => roots.push(candidate),
  }

  Ok(())
}
