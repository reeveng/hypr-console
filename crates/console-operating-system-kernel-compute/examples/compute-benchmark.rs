//! Whole-calculation CPU and Vulkan timings. Run with `just compute-benchmark`.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use console_core_never::Never;
use console_kernel::compute::{Block, MAX_BLOCKS};
use console_operating_system::compute_map;
use console_operating_system::program_runtime::compute::{
  self, Backend, Map, MapProgram, Router, RoutingPolicy, Target, Vulkan, WRAPPING_SUM, Workload,
};
use console_operating_system_files_local::metadata;
use console_operating_system_kernel_compute::{CHECKSUM_KERNEL, Checksums, Output};

const REPETITIONS: u32 = 8;

fn measure<T: Eq>(
  router: &mut Router<'_>,
  work: Workload,
  mut calculate: impl FnMut(Target<'_>) -> io::Result<T>,
) -> io::Result<()> {
  for _ in 0..REPETITIONS {
    router.verify(work, &mut calculate, PartialEq::eq)?;
  }

  let Ok(recorded) = router.history(work);
  let history =
    recorded.ok_or_else(|| io::Error::other("verified runs have no timing history"))?;
  let Ok(serial_average) = history.average(Backend::SerialCpu);
  let serial = serial_average.ok_or_else(|| io::Error::other("serial CPU sample is missing"))?;
  let Ok(cpu_average) = history.average(Backend::Cpu);
  let cpu = cpu_average.ok_or_else(|| io::Error::other("CPU sample is missing"))?;
  let Ok(gpu_average) = history.average(Backend::Vulkan);
  let gpu = gpu_average.ok_or_else(|| io::Error::other("Vulkan sample is missing"))?;
  let route = router.run(work, &mut calculate)?;
  println!(
    "{:<16} {:>8} {:>11.3} {:>11.3} {:>10.3} {:>9?}",
    work.effect,
    work.size,
    serial.as_secs_f64() * 1_000.0,
    cpu.as_secs_f64() * 1_000.0,
    gpu.as_secs_f64() * 1_000.0,
    route.backend,
  );
  Ok(())
}

compute_map! {
  #[cfg_attr(
    dylint_lib = "explicit019_no_if",
    expect(explicit019_no_if, reason = "the shared Rust and GLSL kernel syntax represents a conditional branch with a checked option")
  )]
  static MANDELBROT = [8, 8, 1] |item| {
    let Ok(column): Result<u32, Never> = item.id(0);
    let Ok(row): Result<u32, Never> = item.id(1);
    let Ok(side): Result<u32, Never> = item.extent(0);
    let Ok(column_coordinate): Result<u32, Never> = item.word(column);
    let Ok(row_coordinate): Result<u32, Never> = item.word(u32::wrapping_add(side, row));
    let x: f32 = f32::from_bits(column_coordinate);
    let y: f32 = f32::from_bits(row_coordinate);
    let mut real: f32 = 0.0f32;
    let mut imaginary: f32 = 0.0f32;
    let mut steps: u32 = 0;
    let Ok(step_limit): Result<u32, Never> = item.param(0);

    for _turn in 0u32..step_limit {
      let real_squared: f32 = real * real;
      let imaginary_squared: f32 = imaginary * imaginary;
      let norm: f32 = real_squared + imaginary_squared;

      match (norm >= 4.0f32).then_some(()) {
        Some(()) => { break; }
        None => {}
      }

      let next_real: f32 = real_squared - imaginary_squared + x;
      imaginary = 2.0f32 * real * imaginary + y;
      real = next_real;
      steps = u32::wrapping_add(steps, 1);
    }

    steps
  }
}

#[derive(Clone, Copy)]
struct Fractal {
  side: u32,
  steps: u32,
}

fn fractal(
  target: Target<'_>,
  Fractal { side, steps }: Fractal,
  input: &[u32],
  shader: Option<&Path>,
) -> io::Result<Vec<u32>> {
  compute::map(
    target,
    Map {
      program: MapProgram {
        kernel: &MANDELBROT,
        spirv: shader,
      },
      input,
      dimensions: [side, side, 1],
      parameters: [steps, 0],
    },
  )
}

fn fractal_batch(columns: &[u32], rows: &[u32], limit: u32) -> Result<Vec<u32>, Never> {
  let mut output = Vec::with_capacity(columns.len().within_limits_multiply(rows.len()));

  for &row in rows {
    let y = f32::from_bits(row);

    for &column in columns {
      let x = f32::from_bits(column);
      let mut real = 0.0f32;
      let mut imaginary = 0.0f32;
      let mut steps = 0u32;

      'steps: for _ in 0..limit {
        let real_squared = real * real;
        let imaginary_squared = imaginary * imaginary;

        match ::core::cmp::PartialOrd::partial_cmp(&(real_squared + imaginary_squared), &(4.0)) {
          Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => break 'steps,
          Some(::core::cmp::Ordering::Less) | None => {}
        }

        let next_real = real_squared - imaginary_squared + x;
        imaginary = 2.0 * real * imaginary + y;
        real = next_real;
        steps = steps.wrapping_add(1);
      }

      output.push(steps);
    }
  }

  Ok(output)
}

fn time_cpu(
  expected: &[u32],
  mut calculate: impl FnMut() -> io::Result<Vec<u32>>,
) -> io::Result<Duration> {
  let mut total = Duration::ZERO;

  for run in 0..=REPETITIONS {
    let Ok(start) = console_waiting::clock::SystemMonotonicClock::observe();
    let actual = calculate()?;
    let Ok(elapsed) = console_waiting::clock::SystemMonotonicClock::elapsed_since(start);

    (actual == expected)
      .then_some(())
      .ok_or_else(|| io::Error::other("Mandelbrot results differ"))?;

    match run {
      0 => {}
      _ => total = total.within_limits_add(elapsed),
    }
  }

  Ok(total / REPETITIONS)
}

fn run_cpu() -> io::Result<()> {
  const SIDE: u32 = 256;
  let parameters = Fractal {
    side: SIDE,
    steps: 512,
  };
  let Ok(side) = console_core_number_conversion::index(SIDE);
  let Ok(mixed) = fractal_input(SIDE);
  let uniform = vec![2.0f32.to_bits(); mixed.len()];
  let uniform_result = fractal(Target::SerialCpu, parameters, &uniform, None)?;

  (uniform_result.iter().all(|&steps| steps == 1))
    .then_some(())
    .ok_or_else(|| io::Error::other("uniform Mandelbrot input must escape after one step"))?;

  println!("Mandelbrot mean over {REPETITIONS} checked runs (ms)");
  println!(
    "{:<12} {:>10} {:>10} {:>10}",
    "Input", "Serial", "CPU auto", "Rust batch"
  );

  for (name, input) in [("Uniform exit", uniform), ("Mixed exit", mixed)] {
    let (columns, rows) = input
      .split_at_checked(side)
      .ok_or_else(|| io::Error::other("missing Mandelbrot columns"))?;
    let calculate = |target| fractal(target, parameters, &input, None);
    let expected = calculate(Target::SerialCpu)?;
    let serial = time_cpu(&expected, || calculate(Target::SerialCpu))?;
    let parallel = time_cpu(&expected, || calculate(Target::Cpu))?;
    let batch = time_cpu(&expected, || {
      let Ok(output) = fractal_batch(columns, rows, parameters.steps);
      Ok(output)
    })?;
    println!(
      "{name:<12} {:>10.3} {:>10.3} {:>10.3}",
      serial.as_secs_f64() * 1_000.0,
      parallel.as_secs_f64() * 1_000.0,
      batch.as_secs_f64() * 1_000.0,
    );
  }

  Ok(())
}

enum Profile {
  Standard,
  Large,
  Arena,
  Interleave,
}

struct Programs<'a> {
  worker: &'a Path,
  checksum: &'a Path,
  image: &'a Path,
}

const USAGE: &str = "usage: compute-benchmark --cpu | WORKER CHECKSUM.spv MANDELBROT.spv [standard|large|arena|interleave]";

fn parse_profile(arguments: &[OsString]) -> io::Result<Profile> {
  match arguments {
    [] => Ok(Profile::Standard),
    [name] => parse_standard(name),
    [_, _, ..] => Err(io::Error::other(
      "expected the standard, large, arena, or interleave benchmark profile",
    )),
  }
}

fn parse_standard(name: &OsString) -> io::Result<Profile> {
  match name.to_str() {
    Some("standard") => Ok(Profile::Standard),
    Some("large") => Ok(Profile::Large),
    Some("arena") => Ok(Profile::Arena),
    Some("interleave") => Ok(Profile::Interleave),
    Some(_) | None => Err(io::Error::other(
      "expected the standard, large, arena, or interleave benchmark profile",
    )),
  }
}

fn main() -> io::Result<()> {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let mode = arguments.first().and_then(|name| name.to_str());

  match (mode, arguments.as_slice()) {
    (Some("--cpu"), [_]) => run_cpu(),
    (Some("--cpu"), _) => Err(io::Error::other(USAGE)),
    (Some("--emit-shader"), [_, name]) => main_kernel(name),
    (Some("--emit-shader"), _) => Err(io::Error::other(USAGE)),
    (_, [worker, checksum, image, profile_arguments @ ..]) => {
      main_with_profile_arguments(worker, checksum, image, profile_arguments)
    }
    (_, []) | (_, [_]) | (_, [_, _]) => Err(io::Error::other(USAGE)),
  }
}

fn main_with_profile_arguments(
  worker: &OsString,
  checksum: &OsString,
  image: &OsString,
  profile_arguments: &[OsString],
) -> io::Result<()> {
  let profile = parse_profile(profile_arguments)?;
  run(
    Programs {
      worker: Path::new(worker),
      checksum: Path::new(checksum),
      image: Path::new(image),
    },
    profile,
  )
}

fn main_kernel(name: &OsString) -> io::Result<()> {
  let kernel = match name.to_str() {
    Some("checksum-bench") => &CHECKSUM_KERNEL,
    Some("wrapping-sum") => &WRAPPING_SUM,
    Some("mandelbrot") => &MANDELBROT,
    Some(_) | None => return Err(io::Error::other("unknown benchmark kernel")),
  };
  let glsl = kernel.glsl()?;
  io::stdout().lock().write_all(glsl.as_bytes())
}

fn run(programs: Programs<'_>, profile: Profile) -> io::Result<()> {
  let larger: &[(u32, u32)] = match profile {
    Profile::Standard => &[],
    Profile::Large => &[(1024, 512), (2048, 512), (1024, 4096)],
    Profile::Arena => return run_arena(programs),
    Profile::Interleave => return run_interleave(programs),
  };
  let Ok(worker) = Vulkan::new(programs.worker.to_path_buf());
  let Ok(mut router) = Router::new(Some(&worker), RoutingPolicy::default());
  println!(
    "Average per call over {REPETITIONS} verified runs per target, including setup and transfers"
  );
  println!(
    "{:<16} {:>8} {:>11} {:>11} {:>10} {:>9}",
    "Workload", "Size", "Serial (ms)", "CPU auto (ms)", "GPU (ms)", "Route"
  );

  run_programs(&programs, &mut router)?;

  run_router(&programs, larger, &mut router)
}

fn run_programs(programs: &Programs<'_>, router: &mut Router<'_>) -> io::Result<()> {
  for count in [64, 4_096, MAX_BLOCKS] {
    let blocks: Vec<Block> = (0..count)
      .map(|index| {
        let [first, ..] = index.to_le_bytes();
        [first; 256]
      })
      .collect();
    let effect = Checksums::new(&blocks, Output::Sum)
      .map_err(|fault| io::Error::other(format!("{fault:?}")))?;
    let Ok(workload) = effect.workload();
    measure(router, workload, |target| {
      effect.calculate(target, Some(programs.checksum))
    })?;
  }

  Ok(())
}

fn run_router(
  programs: &Programs<'_>,
  larger: &[(u32, u32)],
  router: &mut Router<'_>,
) -> io::Result<()> {
  for (side, steps) in [(64, 512), (256, 512), (512, 512)]
    .into_iter()
    .chain(larger.iter().copied())
  {
    let work = Workload {
      effect: match steps {
        512 => "Mandelbrot",
        _ => "Mandelbrot 4096",
      },
      size: u64::from(side).wrapping_mul(u64::from(side)),
    };
    let Ok(input) = fractal_input(side);
    let parameters = Fractal { side, steps };
    measure(router, work, |target| {
      fractal(target, parameters, &input, Some(programs.image))
    })?;
  }

  Ok(())
}

fn measure_arena<T: Eq>(
  worker: &Path,
  name: &str,
  size: u32,
  calculate: impl Fn(Target<'_>) -> io::Result<T>,
) -> io::Result<()> {
  let expected = calculate(Target::SerialCpu)?;
  let Ok(device) = Vulkan::new(worker.to_path_buf());
  let checked_call = || {
    let Ok(start) = console_waiting::clock::SystemMonotonicClock::observe();
    let actual = calculate(Target::RequireVulkan(&device))?;
    let Ok(elapsed) = console_waiting::clock::SystemMonotonicClock::elapsed_since(start);

    match Equality::from(actual == expected) {
      Equality::Equal => Ok(elapsed.as_secs_f64() * 1_000.0),
      Equality::Unequal => Err(io::Error::other(format!(
        "{name} GPU result differs at size {size}"
      ))),
    }
  };
  let first = checked_call()?;
  let mut warm = [0.0; 32];

  for sample in &mut warm {
    let checked_value = checked_call()?;
    *sample = checked_value;
  }

  warm.sort_unstable_by(f64::total_cmp);
  let p50 = warm
    .get(15)
    .ok_or_else(|| io::Error::other("missing warm p50"))?;
  let p95 = warm
    .get(30)
    .ok_or_else(|| io::Error::other("missing warm p95"))?;
  println!("{name:<16} {size:>8} {first:>10.3} {p50:>10.3} {p95:>10.3}");
  Ok(())
}

fn run_arena(programs: Programs<'_>) -> io::Result<()> {
  println!("First request in a new worker and 32 warm requests (ms), checked against CPU");
  println!(
    "{:<16} {:>8} {:>10} {:>10} {:>10}",
    "Workload", "Size", "First", "Warm p50", "Warm p95"
  );

  for count in [64u32, 4_096, MAX_BLOCKS] {
    let blocks: Vec<Block> = (0..count)
      .map(|index| {
        let [first, ..] = index.to_le_bytes();
        [first; 256]
      })
      .collect();
    let effect = Checksums::new(&blocks, Output::Sum)
      .map_err(|fault| io::Error::other(format!("{fault:?}")))?;
    measure_arena(programs.worker, "checksum sum", count, |target| {
      effect.calculate(target, Some(programs.checksum))
    })?;
  }

  for side in [64u32, 256, 512] {
    let Ok(input) = fractal_input(side);
    let parameters = Fractal { side, steps: 512 };
    measure_arena(
      programs.worker,
      "Mandelbrot",
      side.within_limits_multiply(side),
      |target| fractal(target, parameters, &input, Some(programs.image)),
    )?;
  }

  Ok(())
}

fn run_interleave(programs: Programs<'_>) -> io::Result<()> {
  let Ok(device) = Vulkan::new(programs.worker.to_path_buf());
  let shaders = [programs.image];

  let passes = [compute::Pass {
    shader: 0,
    groups: [1, 1, 1],
    push: [0; 8],
  }];
  let seed = [0x1234_5678; 4];
  run_initial(&device, shaders, passes, seed)?;

  let export = || {
    device.export(compute::Batch {
      shaders: &shaders,
      passes: &passes,
      input: &seed,
      arena_words: 8,
      output: 2..6,
    })
  };
  let exported = export()?;
  let retained = File::from(exported);
  let retained_metadata = metadata(&retained)?;
  let Ok(started) = console_waiting::clock::SystemMonotonicClock::observe();

  for _ in 0..REPETITIONS {
    run_batch(&device, shaders, passes)?;

    let new_export = export()?;
    let next = File::from(new_export);
    check_export(&retained_metadata, &next)?;
  }

  let Ok(elapsed) = console_waiting::clock::SystemMonotonicClock::elapsed_since(started);
  println!(
    "Mean per readback/export pair over {REPETITIONS} checked pairs (ms) {:.3}",
    elapsed.as_secs_f64() * 1_000.0 / f64::from(REPETITIONS),
  );
  Ok(())
}

fn run_initial(
  device: &Vulkan,
  shaders: [&Path; 1],
  passes: [console_operating_system::program_runtime::compute::Pass; 1],
  seed: [u32; 4],
) -> io::Result<()> {
  let initial = device.dispatch(compute::Batch {
    shaders: &shaders,
    passes: &passes,
    input: &seed,
    arena_words: 8,
    output: 0..8,
  })?;

  (initial == [seed, [0; 4]].concat())
    .then_some(())
    .ok_or_else(|| {
      io::Error::other("the seeded arena did not contain the input and clear tail")
    })?;

  let clean = device.dispatch(compute::Batch {
    shaders: &shaders,
    passes: &passes,
    input: &[],
    arena_words: 4,
    output: 0..4,
  })?;

  match clean.as_slice() {
    [0, 0, 0, 0] => {}
    _ => {
      return Err(io::Error::other(
        "the next dispatch did not receive a clear arena",
      ));
    }
  }

  Ok(())
}

fn run_batch(
  device: &Vulkan,
  shaders: [&Path; 1],
  passes: [console_operating_system::program_runtime::compute::Pass; 1],
) -> io::Result<()> {
  let batch = compute::Batch {
    shaders: &shaders,
    passes: &passes,
    input: &[],
    arena_words: 4,
    output: 0..4,
  };
  let reply = device.dispatch(batch)?;

  match reply.as_slice() {
    [0, 0, 0, 0] => {}
    _ => {
      return Err(io::Error::other(
        "interleaved readback exposed uncleared arena contents",
      ));
    }
  }

  Ok(())
}

fn check_export(retained: &Metadata, next: &File) -> io::Result<()> {
  let observed = metadata(next)?;
  let distinct = (retained.dev(), retained.ino()) != (observed.dev(), observed.ino());
  let same_size = observed.len() == retained.len();

  match (distinct, same_size) {
    (true, true) => Ok(()),
    (false, _) => Err(io::Error::other("an export reused a live buffer")),
    (true, false) => Err(io::Error::other(
      "the export size changed between dispatches",
    )),
  }
}

fn fractal_input(side: u32) -> Result<Vec<u32>, console_core_never::Never> {
  use console_core_number_conversion::nearest_f32_from_u64;

  let Ok(width) = nearest_f32_from_u64(u64::from(side));
  let columns = (0..side).map(|index| {
    let Ok(column) = nearest_f32_from_u64(u64::from(index));
    -2.25 + 3.0 * (column / width)
  });
  let rows = (0..side).map(|index| {
    let Ok(row) = nearest_f32_from_u64(u64::from(index));
    -1.5 + 3.0 * (row / width)
  });

  Ok(columns.chain(rows).map(f32::to_bits).collect())
}
