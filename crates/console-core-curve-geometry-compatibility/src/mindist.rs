//! Minimum distance between two Bézier curves
//!
//! This implements the algorithm in "Computing the minimum distance between
//! two Bézier curves", Chen et al., *Journal of Computational and Applied
//! Mathematics* 229(2009), 294-301
//!
//! Copyright 2021 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Vec2;

use core::cmp::Ordering::{Equal, Greater, Less};

#[cfg(not(any(feature = "std", test)))]
#[allow(
  unused_imports,
  reason = "unified dependency features can supply std float methods even in a no_std build"
)]
use crate::common::FloatFuncs;

use console_core_curve_geometry::integration::Accuracy;
use console_core_fixed_capacity_vectors::FixedVec;
use console_core_never::Never;

#[derive(Clone, Copy)]
struct Region<T> {
  u: [T; 2],
  v: [T; 2],
  bound: T,
}

#[derive(Clone, Copy)]
struct Coefficient<T> {
  index: [u8; 2],
  value: T,
}

struct Surface<T> {
  degrees: [u8; 2],
  terms: FixedVec<Coefficient<T>, 49>,
}

enum Minimum {
  Corner([u8; 2]),
  Interior([u8; 2]),
}

impl Minimum {
  fn locate(edges: [bool; 4], index: [u8; 2]) -> Result<Self, Never> {
    Ok(match edges {
      [true, _, true, _] => Self::Corner([0, 0]),
      [true, _, _, true] => Self::Corner([0, 1]),
      [_, true, true, _] => Self::Corner([1, 0]),
      [_, true, _, true] => Self::Corner([1, 1]),
      _ => Self::Interior(index),
    })
  }
}

type Sample = (f64, f64, f64);

fn closer(current: Sample, candidate: Sample) -> Result<Sample, Never> {
  Ok(match candidate.0.partial_cmp(&current.0) {
    Some(Less) => candidate,
    Some(Equal | Greater) | None => current,
  })
}

fn degree(points: &[Vec2]) -> Result<u8, Never> {
  Ok(match points {
    [_, _, _, _] => 3,
    [_, _, _] => 2,
    [_, _] => 1,
    _ => 0,
  })
}

impl Surface<f64> {
  fn build([first, second]: [&[Vec2]; 2]) -> Result<Self, Never> {
    let Ok(n) = degree(first);
    let Ok(m) = degree(second);
    let degrees = [n.wrapping_mul(2), m.wrapping_mul(2)];
    let [rows, columns] = degrees;
    let mut terms = FixedVec::new();

    for r in 0..=rows {
      for k in 0..=columns {
        let index = [r, k];
        let Ok(value) = distance_coefficient(index, [first, second]);
        terms.push(Coefficient { index, value });
      }
    }

    Ok(Self { degrees, terms })
  }

  fn sample(&self, [u, v]: [f64; 2]) -> Result<Sample, Never> {
    let [n, m] = self.degrees;
    let mut sum = 0.0;

    for &Coefficient {
      index: [r, k],
      value,
    } in &self.terms
    {
      let Ok(left) = basis([n, r], Parameter(u));
      let Ok(right) = basis([m, k], Parameter(v));
      sum += value * left * right;
    }

    Ok((sum, u, v))
  }

  fn minimum(&self) -> Result<Option<(Minimum, Accuracy<f64>)>, Never> {
    let [rows, columns] = self.degrees;
    let interior = self.terms.iter().reject(|term| {
      let [r, k] = term.index;

      matches!((r == rows, k == columns), (true, _) | (_, true))
    });
    let best = match interior.clone().min_by(|a, b| a.value.total_cmp(&b.value)) {
      Some(term) => term,
      None => return Ok(None),
    };
    let Ok(corners) = self.edge_minima(interior);
    let Ok(location) = Minimum::locate(corners, best.index);
    Ok(Some((location, Accuracy(best.value))))
  }

  fn edge_minima<'a>(
    &self,
    interior: impl Iterator<Item = &'a Coefficient<f64>>,
  ) -> Result<[bool; 4], Never> {
    let [rows, columns] = self.degrees;
    let mut corners = [true; 4];

    for &Coefficient {
      index: [r, k],
      value,
    } in interior
    {
      let edges = [[0, k], [rows, k], [r, 0], [r, columns]];

      for (possible, index) in corners.iter_mut().zip(edges) {
        let edge = self.terms.iter().find(|term| term.index == index);

        match edge {
          Some(term) => *possible &= !matches!(value.partial_cmp(&term.value), Some(Less)),
          None => *possible = false,
        }
      }
    }

    Ok(corners)
  }

  fn corners(&self, region: Region<f64>) -> Result<[Sample; 4], Never> {
    let [a, b] = region.u;
    let [c, d] = region.v;
    Ok([[a, c], [a, d], [b, c], [b, d]].map(|point| {
      let Ok(sample) = self.sample(point);
      sample
    }))
  }
}

use console_core_curve_geometry::bezier::Parameter;
use console_core_iteration::Reject;

impl Region<f64> {
  fn split(
    self,
    [i, j]: [u8; 2],
    [n, m]: [u8; 2],
    Accuracy(bound): Accuracy<f64>,
  ) -> Result<[Self; 4], Never> {
    let [a, b] = self.u;
    let [c, d] = self.v;
    let fraction = |index, degree| match index {
      0 => 0.5,
      other => f64::from(other) / f64::from(degree),
    };
    let u = a + (b - a) * fraction(i, n);
    let v = c + (d - c) * fraction(j, m);
    Ok([
      Self {
        u: [a, u],
        v: [c, v],
        bound,
      },
      Self {
        u: [a, u],
        v: [v, d],
        bound,
      },
      Self {
        u: [u, b],
        v: [c, v],
        bound,
      },
      Self {
        u: [u, b],
        v: [v, d],
        bound,
      },
    ])
  }
}

pub(crate) fn min_dist_param(
  curves: [&[Vec2]; 2],
  Accuracy(epsilon): Accuracy<f64>,
) -> Result<Sample, Never> {
  let Ok(surface) = Surface::build(curves);
  let Ok(minimum) = surface.minimum();
  let root = Region {
    u: [0., 1.],
    v: [0., 1.],
    bound: f64::INFINITY,
  };

  match minimum {
    Some((Minimum::Corner([x, y]), _)) => surface.sample([f64::from(x), f64::from(y)]),
    Some((Minimum::Interior(index), limit)) => {
      surface.search(root, (index, limit), Accuracy(epsilon.max(f64::EPSILON)))
    }
    None => surface.sample([0., 0.]),
  }
}

impl Surface<f64> {
  fn search(
    &self,
    root: Region<f64>,
    (index, limit): ([u8; 2], Accuracy<f64>),
    Accuracy(epsilon): Accuracy<f64>,
  ) -> Result<Sample, Never> {
    let mut pending = alloc::vec![root];
    let Ok(mut best) = self.sample([0., 0.]);

    for _ in 0..1_048_576 {
      let region = match pending.pop() {
        Some(next) => next,
        None => break,
      };
      let Ok([a, b, c, d]) = self.corners(region);

      best = [a, b, c, d].into_iter().fold(best, |current, sample| {
        let Ok(next) = closer(current, sample);
        next
      });

      let alpha = a.0.min(b.0).min(c.0).min(d.0);
      let [u0, u1] = region.u;
      let [v0, v1] = region.v;

      match (
        alpha > region.bound,
        alpha <= limit.0,
        (u1 - u0) < epsilon,
        (v1 - v0) < epsilon,
      ) {
        (false, false, false, false) => {
          let Ok(children) = region.split(index, self.degrees, Accuracy(alpha));
          pending.extend(children.into_iter().rev());
        }
        _ => {}
      }
    }

    Ok(best)
  }
}

fn weighted(points: &[Vec2], r: u8) -> Result<(Vec2, f64), Never> {
  let Ok(n) = degree(points);
  let Ok(total) = choose([n.wrapping_mul(2), r]);
  let mut vector = Vec2::ZERO;
  let mut square = 0.0;

  for (i, &left) in (0..=n).zip(points) {
    let j = match r.checked_sub(i) {
      Some(index) => index,
      None => break,
    };
    let Ok(position) = console_core_number_conversion::index(j);
    let right = match points.get(position) {
      Some(point) => *point,
      None => continue,
    };
    let Ok(a) = choose([n, i]);
    let Ok(b) = choose([n, j]);
    let numerator = f64::from(a.wrapping_mul(b));
    vector += left * numerator / f64::from(total);
    square += left.dot(right) * (numerator / f64::from(total));
  }

  Ok((vector, square))
}

fn distance_coefficient([r, k]: [u8; 2], [first, second]: [&[Vec2]; 2]) -> Result<f64, Never> {
  let Ok((left, a)) = weighted(first, r);
  let Ok((right, b)) = weighted(second, k);
  Ok(a + b - 2.0 * left.dot(right))
}

fn basis([n, i]: [u8; 2], Parameter(t): Parameter<f64>) -> Result<f64, Never> {
  let Ok(weight) = choose([n, i]);
  Ok(f64::from(weight) * (1.0 - t).powi(i32::from(n.wrapping_sub(i))) * t.powi(i32::from(i)))
}

fn choose([n, k]: [u8; 2]) -> Result<u32, Never> {
  let mut product = 1_u32;

  for i in 1..=k {
    let factor = n.wrapping_sub(i).wrapping_add(1);
    product = match product
      .wrapping_mul(u32::from(factor))
      .checked_div(u32::from(i))
    {
      Some(next) => next,
      None => return Ok(0),
    };
  }

  Ok(product)
}

#[cfg(test)]
mod tests {
  use crate::mindist::weighted;
  use crate::mindist::{choose, distance_coefficient};
  use crate::param_curve::ParamCurve;
  use crate::{CubicBez, Line, PathSeg, Vec2};
  use alloc::vec;

  #[test]
  fn test_choose() {
    assert_eq!(choose([6, 0]), Ok(1));
    assert_eq!(choose([6, 1]), Ok(6));
    assert_eq!(choose([6, 2]), Ok(15));
  }

  #[test]
  fn test_d_rk() {
    let bez1 = vec![
      Vec2::new(129.0, 139.0),
      Vec2::new(190.0, 139.0),
      Vec2::new(201.0, 364.0),
      Vec2::new(90.0, 364.0),
    ];
    let bez2 = vec![
      Vec2::new(309.0, 159.0),
      Vec2::new(178.0, 159.0),
      Vec2::new(215.0, 408.0),
      Vec2::new(309.0, 408.0),
    ];
    let Ok((_, b)) = weighted(&bez2, 1);
    assert!((b - 80283.0).abs() < 0.005, "B_1(Q)={b:?}");
    let Ok(d) = distance_coefficient([0, 1], [&bez1, &bez2]);
    assert!((d - 9220.0).abs() < 0.005, "D={d:?}");
  }

  #[test]
  fn test_mindist() {
    let bez1 = PathSeg::Cubic(CubicBez::new(
      (129.0, 139.0),
      (190.0, 139.0),
      (201.0, 364.0),
      (90.0, 364.0),
    ));
    let bez2 = PathSeg::Cubic(CubicBez::new(
      (309.0, 159.0),
      (178.0, 159.0),
      (215.0, 408.0),
      (309.0, 408.0),
    ));
    let mindist = bez1.min_dist(bez2, 0.001);
    assert!((mindist.distance - 50.9966).abs() < 0.5);
  }

  #[test]
  fn test_overflow() {
    let bez1 = PathSeg::Cubic(CubicBez::new(
      (232.0, 126.0),
      (134.0, 126.0),
      (139.0, 232.0),
      (141.0, 301.0),
    ));
    let bez2 = PathSeg::Line(Line::new((359.0, 416.0), (367.0, 755.0)));
    let mindist = bez1.min_dist(bez2, 0.001);
    assert!((mindist.distance - 246.4731222669117).abs() < 0.5);
  }

  #[test]
  fn test_out_of_order() {
    let bez1 = PathSeg::Cubic(CubicBez::new(
      (287.0, 182.0),
      (346.0, 277.0),
      (356.0, 299.0),
      (359.0, 416.0),
    ));
    let bez2 = PathSeg::Line(Line::new((141.0, 301.0), (152.0, 709.0)));
    let mindist1 = bez1.min_dist(bez2, 0.5);
    let mindist2 = bez2.min_dist(bez1, 0.5);
    assert!((mindist1.distance - mindist2.distance).abs() < 0.5);
  }

  #[test]
  fn test_line_curve() {
    let line = PathSeg::Line(Line::new((929.0, 335.0), (911.0, 340.0)));

    let line_as_bez = PathSeg::Cubic(CubicBez::new(
      line.eval(0.0),
      line.eval(1.0 / 3.0),
      line.eval(2.0 / 3.0),
      line.eval(1.0),
    ));

    let bez2 = PathSeg::Cubic(CubicBez::new(
      (1052.0, 401.0),
      (1048.0, 305.0),
      (1046.0, 216.0),
      (1054.0, 146.0),
    ));
    let mindist_as_bez = line_as_bez.min_dist(bez2, 0.5);
    let mindist_as_line = line.min_dist(bez2, 0.5);
    assert!((mindist_as_line.distance - mindist_as_bez.distance).abs() < 0.5);
  }
}
