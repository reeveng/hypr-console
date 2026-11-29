//! Compare replies from the checksum effect against the kernel CPU reference.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use console_core_effect::{AsyncLayer, Effect, Exit, Runtime};
use console_kernel::compute::hosted::{CHECKSUM_KERNEL, Checksummed, Output, checksums_effect};
use console_kernel::compute::{BLOCK_BYTES, Block, MAX_BLOCKS, checksum_sum, checksums};
use console_operating_system_linux::program_runtime::compute::effect::{
  Compute, ComputeError, VulkanMode,
};
use console_operating_system_linux::program_runtime::compute::{
  MapKernel, RoutingPolicy, WRAPPING_SUM,
};

fn input(count: u32) -> io::Result<Vec<Block>> {
  let bounded = count.min(MAX_BLOCKS);

  match bool::then_some(count == bounded, ()) {
    Some(()) => {}
    None => return Err(io::Error::other("too many checksum blocks")),
  }

  let mut seed = 0x7a11_5039_u32;
  let blocks = (0..bounded)
    .map(move |position| match position.wrapping_rem(5) {
      0 => [0; BLOCK_BYTES],
      1 => [255; BLOCK_BYTES],
      _ => {
        let mut bytes = [0; BLOCK_BYTES];

        for byte in &mut bytes {
          seed ^= seed.wrapping_shl(13);
          seed ^= seed.wrapping_shr(17);
          seed ^= seed.wrapping_shl(5);
          let [low, ..] = seed.to_le_bytes();
          *byte = low;
        }

        bytes
      }
    })
    .collect();

  Ok(blocks)
}

#[derive(Clone, Copy)]
enum Report {
  Silent,
  Stdout,
}

#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the two checksum recipes reuse one immutable input buffer. Sharing avoids duplicating every block for the comparison"
  )
)]
fn compare(
  count: u32,
  shader: Option<PathBuf>,
  report: Report,
) -> io::Result<Effect<(), ComputeError, Compute>> {
  let input = input(count)?;
  let blocks: Arc<[Block]> = Arc::from(input);
  let reference_error = |fault| io::Error::other(format!("{fault:?}"));
  let mut words = vec![0; blocks.len()];
  checksums(&blocks, &mut words).map_err(reference_error)?;
  let serial = words.iter().copied().fold(0, u32::wrapping_add);
  let block_results = Arc::new(Checksummed::Blocks(words.clone()));
  let tree = checksum_sum(&blocks, &mut words).map_err(reference_error)?;

  match bool::then_some(serial == tree, ()) {
    Some(()) => {}
    None => {
      return Err(io::Error::other(format!(
        "checksum reduction mismatch for {count} blocks: serial {serial:08x}, tree {tree:08x}"
      )));
    }
  }

  let mapped = checksums_effect(Arc::clone(&blocks), Output::Blocks, shader.clone())
    .map_err(reference_error)?;
  let reduced = checksums_effect(blocks, Output::Sum, shader).map_err(reference_error)?;
  Ok(mapped.and_then(move |reply| {
    let compared = match (reply == *block_results).then_some(()) {
      Some(()) => reduced.clone(),
      None => return mismatch(count, Output::Blocks),
    };
    compared.and_then(move |reduced_reply| {
      match (
        (reduced_reply == Checksummed::Sum(tree)).then_some(()),
        report,
      ) {
        (Some(()), Report::Silent) => Effect::from_async(|_| async { Ok(()) }),
        (Some(()), Report::Stdout) => Effect::from_async(move |_| async move {
          writeln!(
            io::stdout().lock(),
            "Checksum effect matched the reference for {count} blocks and reduction {tree:08x}"
          )
          .map_err(ComputeError::from)
        }),
        (None, _) => mismatch(count, Output::Sum),
      }
    })
  }))
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "constructing a failing recipe stages the typed error for execution"
  )
)]
fn mismatch<A: Send + 'static>(count: u32, output: Output) -> Effect<A, ComputeError, Compute> {
  Effect::from_async(move |_| async move {
    Err(ComputeError::from(io::Error::other(format!(
      "effect reply mismatch for {count} blocks and {output:?}"
    ))))
  })
}

enum Route {
  Require,
  Prefer,
  Automatic,
}

enum Command<'a> {
  Shader(&'static MapKernel),
  Cpu,
  Vulkan {
    worker: &'a Path,
    shader: &'a Path,
    route: Route,
  },
}

const USAGE: &str = "usage: gpu-checksums [--emit-shader [checksums|wrapping-sum] | [--prefer|--auto] WORKER CHECKSUMS.spv]";

fn command(arguments: &[OsString]) -> io::Result<Command<'_>> {
  let mode = arguments.first().and_then(|flag| flag.to_str());

  match (mode, arguments) {
    (_, []) => Ok(Command::Cpu),
    (Some("--emit-shader"), [_]) => Ok(Command::Shader(&CHECKSUM_KERNEL)),
    (Some("--emit-shader"), [_, name]) => {
      let kernel = match name.to_str() {
        Some("checksums") => &CHECKSUM_KERNEL,
        Some("wrapping-sum") => &WRAPPING_SUM,
        Some(_) | None => return Err(io::Error::other("unknown checksum shader")),
      };
      Ok(Command::Shader(kernel))
    }
    (Some("--prefer"), [_, worker, shader]) => Ok(Command::Vulkan {
      worker: Path::new(worker),
      shader: Path::new(shader),
      route: Route::Prefer,
    }),
    (Some("--auto"), [_, worker, shader]) => Ok(Command::Vulkan {
      worker: Path::new(worker),
      shader: Path::new(shader),
      route: Route::Automatic,
    }),
    (Some("--emit-shader" | "--prefer" | "--auto"), _) => Err(io::Error::other(USAGE)),
    (_, [worker, shader]) => Ok(Command::Vulkan {
      worker: Path::new(worker),
      shader: Path::new(shader),
      route: Route::Require,
    }),
    (_, [_] | [_, _, ..]) => Err(io::Error::other(USAGE)),
  }
}

fn main() -> io::Result<()> {
  let arguments: Vec<_> = std::env::args_os().skip(1).collect();
  let requested = command(&arguments)?;

  match requested {
    Command::Shader(kernel) => {
      let glsl = kernel.glsl()?;
      io::stdout().lock().write_all(glsl.as_bytes())
    }
    Command::Cpu => run(Compute::cpu_layer(), None, Report::Stdout),
    Command::Vulkan {
      worker,
      shader,
      route,
    } => {
      let mode = match route {
        Route::Require => VulkanMode::Require,
        Route::Prefer => VulkanMode::Prefer,
        Route::Automatic => VulkanMode::Automatic(RoutingPolicy::default()),
      };
      run(Compute::cpu_layer(), None, Report::Silent)?;
      run(
        Compute::vulkan_layer(worker.to_path_buf(), mode),
        Some(shader.to_path_buf()),
        Report::Stdout,
      )
    }
  }
}

fn run(
  layer: AsyncLayer<Compute, ComputeError>,
  shader: Option<PathBuf>,
  report: Report,
) -> io::Result<()> {
  let mut program = Effect::from_async(|_| async { Ok(()) });

  for count in [0, 1, 2, 3, 63, 64, 65, 127, 128, 129, 4097, MAX_BLOCKS] {
    let check = compare(count, shader.clone(), report)?;
    program = program.and_then(move |()| check.clone());
  }

  let running = Runtime::default().start(layer.provide(program), ())?;

  match running.wait() {
    Exit::Success(()) => Ok(()),
    Exit::Failure(cause) => Err(io::Error::other(cause.to_string())),
  }
}
