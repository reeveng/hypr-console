//! Benchmarks of the quartic equation solver.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use std::hint::black_box;

use kurbo::{CubicBez, ParamCurveNearest, Point, QuadBez};

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "bench_nearest_quadratic preserves its signature because Criterion invokes this benchmark callback for its side effects and requires a unit return type"
  )
)]
fn bench_nearest_quadratic(cc: &mut Criterion) {
  let q = QuadBez {
    p0: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((-1.0, -1.0)),
    p1: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((0.0, 2.0)),
    p2: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((1.0, -1.0)),
  };
  let p = Point::new(0.0, 0.0);

  for acc in [1e-3, 1e-6, 1e-12] {
    cc.bench_with_input(
      BenchmarkId::new("quadratic nearest point", acc),
      &acc,
      |bb, acc_2| {
        bb.iter(|| black_box(q).nearest(black_box(p), *acc_2));
      },
    );
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "bench_nearest_cubic preserves its signature because Criterion invokes this benchmark callback for its side effects and requires a unit return type"
  )
)]
fn bench_nearest_cubic(cc: &mut Criterion) {
  let c = CubicBez {
    p0: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((-1.0, -1.0)),
    p1: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((0.0, 2.0)),
    p2: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((1.0, -1.0)),
    p3: <::kurbo::Point as ::core::convert::From<(f64, f64)>>::from((2.0, 2.0)),
  };
  let p = Point::new(0.0, 0.0);

  for acc in [1e-3, 1e-6, 1e-12] {
    cc.bench_with_input(
      BenchmarkId::new("cubic nearest point", acc),
      &acc,
      |bb, acc_2| {
        bb.iter(|| black_box(c).nearest(black_box(p), *acc_2));
      },
    );
  }
}

criterion_group!(benches, bench_nearest_quadratic, bench_nearest_cubic);
criterion_main!(benches);
