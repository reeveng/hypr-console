//! Benchmarks of cubic arclength approaches.
//!
//! Copyright 2018 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use std::hint::black_box;

use kurbo::{CubicBez, ParamCurveArclen};

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "bench_cubic_arclen preserves its signature because Criterion invokes this benchmark callback for its side effects and requires a unit return type"
  )
)]
fn bench_cubic_arclen(cc: &mut Criterion) {
  {
    let mut group = cc.benchmark_group("cubic_arclen");

    for accuracy in [1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9] {
      group.bench_with_input(
        BenchmarkId::from_parameter(accuracy),
        &accuracy,
        |b, &accuracy_2| {
          let c = CubicBez::new((0.0, 0.0), (1.0 / 3.0, 0.0), (2.0 / 3.0, 1.0), (1.0, 1.0));
          b.iter(|| black_box(c).arclen(accuracy_2));
        },
      );
    }
  }

  cc.bench_function("cubic_arclen degenerate", |b| {
    let c = CubicBez::new((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
    b.iter(|| black_box(c).arclen(1e-6));
  });
}

criterion_group!(benches, bench_cubic_arclen);
criterion_main!(benches);
