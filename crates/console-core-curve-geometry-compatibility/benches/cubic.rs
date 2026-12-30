//! Benchmarks of the cubic equation solver.
//!
//! Copyright 2022 the Kurbo Authors
//! SPDX-License-Identifier: Apache-2.0 OR MIT

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

use kurbo::common::solve_cubic;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  allow(
    explicit002_infallible_result,
    reason = "bench_cubic preserves its signature because Criterion invokes this benchmark callback for its side effects and requires a unit return type"
  )
)]
fn bench_cubic(cc: &mut Criterion) {
  let (x1, x2, x3) = (1.0, 2.0, 3.0);
  let a = -(x1 + x2 + x3);
  let b = x1 * x2 + x1 * x3 + x2 * x3;
  let c = -x1 * x2 * x3;

  cc.bench_function("cubic roots", |bb| {
    bb.iter(|| solve_cubic(black_box(c), black_box(b), black_box(a), 1.0));
  });
}

criterion_group!(benches, bench_cubic);
criterion_main!(benches);
