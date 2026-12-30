use std::hint::black_box;

use console_applications::{counts, narrow};
use console_core_arithmetic::WithinLimitsSubtract;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Criterion invokes this callback with a unit return type"
  )
)]
fn launcher_search(criterion: &mut Criterion) {
  let mut group = criterion.benchmark_group("launcher_search");
  let names = [
    "Firefox",
    "Files",
    "Photo Library",
    "Music Player",
    "Profile Manager",
    "Settings",
    "Calculator",
    "Terminal",
  ];

  for count in [64_u64, 512, 1_000_000] {
    let applications: Vec<_> = (0..count)
      .flat_map(|_| names)
      .zip(0..count)
      .map(|(name, index)| format!("{name} {index}"))
      .collect();
    let Ok(counted) = counts::read("8 Firefox 0\n4 Files 1\n");
    let _build = group.bench_function(BenchmarkId::new("order_and_index", count), |bencher| {
      bencher.iter(|| {
        let Ok(ordered) = counts::order(black_box(&applications), &counted);
        narrow::Catalogue::ordered(ordered)
      });
    });
    let Ok(ordered) = counts::order_owned(applications, &counted);
    let Ok(catalogue) = narrow::Catalogue::ordered(ordered);
    let _full = group.bench_function(BenchmarkId::new("typed_fi", count), |bencher| {
      bencher.iter(|| {
        let Ok(matches) = catalogue.matching(black_box("fi"));
        matches.map(String::from).collect::<Vec<_>>()
      });
    });
    let _last = group.bench_function(BenchmarkId::new("last", count), |bencher| {
      bencher.iter(|| {
        catalogue.page(
          "",
          black_box(count.within_limits_subtract(narrow::PAGE_SIZE)),
        )
      });
    });

    for (case, query) in [
      ("empty", ""),
      ("one_letter", "f"),
      ("late_letter", "t"),
      ("missing_letter", "z"),
      ("prefix", "fi"),
      ("substring", "ayer"),
      ("rare", "999999"),
      ("rare_phrase", "player 99999"),
      ("near_miss", "firefire"),
      ("missing", "unknown"),
    ] {
      let _page = group.bench_function(BenchmarkId::new(case, count), |bencher| {
        bencher.iter(|| catalogue.page(black_box(query), 0));
      });
    }
  }

  group.finish();
}

criterion_group!(benches, launcher_search);
criterion_main!(benches);
