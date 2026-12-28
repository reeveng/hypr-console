//! Run with cargo bench -p console-core-randomness --features host --bench issuance.
//! Each shared registry starts empty. Growth is timed, destruction is excluded.
//! Stream selection models Redox randd reading repeatedly from one open handle.
//! Each size starts with a fresh generator that persists across samples. Only startup
//! includes obtaining a fresh seed. No daemon transport or hardware RNG is simulated.

use console_core_never::Never;
use console_core_randomness::{
  Claim, Delivery, Randomness, SharedRegistry, SystemRandomness, Uuid,
};
use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use rand_chacha::ChaCha20Rng;
use rand_core::{Rng, SeedableRng};
use std::hint::black_box;
use std::io;

const COUNT: u64 = 1024;

enum Worker {}

enum Reads {
  Continuous,
  SelectStream,
}

struct Generator {
  rng: ChaCha20Rng,
  reads: Reads,
}

impl Generator {
  fn seeded(reads: Reads) -> io::Result<Self> {
    let mut seed = [0; 32];
    SystemRandomness.fill(&mut seed)?;
    Ok(Self {
      rng: ChaCha20Rng::from_seed(seed),
      reads,
    })
  }
}

impl Randomness for Generator {
  type Error = io::Error;

  fn fill(&mut self, bytes: &mut [u8]) -> io::Result<()> {
    match self.reads {
      Reads::Continuous => {}
      Reads::SelectStream => self.rng.set_stream(black_box(7)),
    }

    self.rng.fill_bytes(bytes);
    Ok(())
  }
}

fn bytes<const N: usize>(source: &mut impl Randomness<Error = io::Error>) -> io::Result<()> {
  let mut output = [0; N];
  source.fill(&mut output)?;
  black_box(&output);
  Ok(())
}

fn stream(ids: &SharedRegistry, delivery: Delivery) -> io::Result<()> {
  let Ok(mut issued) = ids.identifier_stream::<Worker>(COUNT, delivery);

  for _ in 0..COUNT {
    let next = issued.next().ok_or(io::ErrorKind::UnexpectedEof)?;
    let id = next?;
    black_box(id);
  }

  Ok(())
}

fn batches(ids: &SharedRegistry) -> io::Result<()> {
  for _ in (0..COUNT).step_by(16) {
    let mut batch = ids.identifiers::<Worker, 16>()?;

    for _ in 0..16 {
      let id = batch.next().ok_or(io::ErrorKind::UnexpectedEof)?;
      black_box(id);
    }
  }

  Ok(())
}

fn individual(ids: &SharedRegistry) -> io::Result<()> {
  for _ in 0..COUNT {
    let id = ids.identifier::<Worker>()?;
    black_box(id);
  }

  Ok(())
}

fn single(
  ids: &SharedRegistry,
  source: &mut impl Randomness<Error = io::Error>,
) -> io::Result<()> {
  for _ in 0..COUNT {
    let id = ids.reserve_identifier::<Worker>(source, |_| Ok(Claim::Reserved))?;
    black_box(id);
  }

  Ok(())
}

fn measure_bytes<const N: usize, S: Randomness<Error = io::Error>>(
  group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
  make_source: &impl Fn() -> io::Result<S>,
) -> io::Result<()> {
  let mut source = make_source()?;
  let size = u64::try_from(N).map_err(io::Error::other)?;
  group.throughput(Throughput::Bytes(size));
  group.bench_function(BenchmarkId::new("bytes", N), move |bench| {
    let generator = &mut source;
    bench.iter(move || assert!(matches!(bytes::<N>(generator), Ok(()))));
  });
  Ok(())
}

fn source_cases<S: Randomness<Error = io::Error>>(
  criterion: &mut Criterion,
  name: &str,
  make_source: impl Fn() -> io::Result<S>,
) -> io::Result<()> {
  let mut group = criterion.benchmark_group(name);
  measure_bytes::<16, _>(&mut group, &make_source)?;
  measure_bytes::<256, _>(&mut group, &make_source)?;
  measure_bytes::<4096, _>(&mut group, &make_source)?;
  let mut source = make_source()?;
  group.throughput(Throughput::Elements(COUNT));
  group.bench_function("reserved v4", move |bench| {
    let generator = &mut source;
    bench.iter_batched_ref(
      SharedRegistry::default,
      move |ids| assert!(matches!(single(ids, generator), Ok(()))),
      BatchSize::PerIteration,
    );
  });
  group.finish();
  Ok(())
}

fn delivery_cases(criterion: &mut Criterion) -> Result<(), Never> {
  let mut group = criterion.benchmark_group("uuid v4");
  group.throughput(Throughput::Elements(COUNT));
  group.bench_function("unreserved system", |bench| {
    bench.iter(|| {
      for _ in 0..COUNT {
        let id = Uuid::<Worker>::v4(|out| SystemRandomness.fill(out));
        assert!(matches!(black_box(id), Ok(_)));
      }
    });
  });

  for (name, delivery) in [
    ("immediate", Delivery::Immediate),
    ("buffered", Delivery::Buffered),
  ] {
    group.bench_function(name, |bench| {
      bench.iter_batched_ref(
        SharedRegistry::default,
        |ids| assert!(matches!(stream(ids, delivery), Ok(()))),
        BatchSize::PerIteration,
      );
    });
  }

  type Issue = fn(&SharedRegistry) -> io::Result<()>;
  let cases: [(&str, Issue); 2] = [("individual", individual), ("batches of 16", batches)];

  for (name, issue) in cases {
    group.bench_function(name, |bench| {
      bench.iter_batched_ref(
        SharedRegistry::default,
        |ids| assert!(matches!(issue(ids), Ok(()))),
        BatchSize::PerIteration,
      );
    });
  }

  group.finish();
  Ok(())
}

fn main() -> io::Result<()> {
  let mut criterion = Criterion::default().configure_from_args();
  criterion.bench_function("system seed and first 16 bytes", |bench| {
    bench.iter(|| {
      let result = Generator::seeded(Reads::Continuous).and_then(|mut rng| bytes::<16>(&mut rng));
      assert!(matches!(result, Ok(())));
    });
  });
  source_cases(&mut criterion, "system", || Ok(SystemRandomness))?;
  source_cases(&mut criterion, "local chacha20", || {
    Generator::seeded(Reads::Continuous)
  })?;
  source_cases(&mut criterion, "stream selection", || {
    Generator::seeded(Reads::SelectStream)
  })?;
  let Ok(()) = delivery_cases(&mut criterion);
  criterion.final_summary();
  Ok(())
}
