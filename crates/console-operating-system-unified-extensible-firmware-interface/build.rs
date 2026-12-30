//! Builds native user programs and embeds Calculator when given a system directory.

use console_core_arithmetic::WithinLimitsAdd;
mod native_target;
mod renderer;

use std::env;
use std::io::{self, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use console_program_lifetime::Effect;
use native_target::NativeTarget;
use renderer::{BuildTools, Compiler, LocalBuildTools, ProgramSource};

const PAGE_BYTES: u64 = 4096;

#[must_use = "this effect does nothing until it is run"]
fn calculator_payload<Dependency: BuildTools>(
  system: &Path,
) -> impl Effect<Vec<u8>, io::Error, Dependency> {
  move |files: &mut Dependency| read_calculator(system, files)
}

enum CalculatorFile {
  Missing,
  Present(std::fs::Metadata),
}

fn missing_calculator(
  error: io::Error,
  files: &mut impl BuildTools,
  system: &Path,
) -> io::Result<CalculatorFile> {
  let directory = (error.kind() == ErrorKind::NotFound)
    .then_some(files)
    .map(|tools| tools.metadata(system));

  match directory {
    Some(Ok(metadata)) => metadata
      .is_dir()
      .then_some(CalculatorFile::Missing)
      .ok_or(error),
    Some(Err(_directory_unavailable)) => Err(error),
    None => Err(error),
  }
}

fn calculator_file(
  files: &mut impl BuildTools,
  path: &Path,
  system: &Path,
) -> io::Result<CalculatorFile> {
  match files.metadata(path) {
    Ok(metadata) => Ok(CalculatorFile::Present(metadata)),
    Err(error) => missing_calculator(error, files, system),
  }
}

fn page_file(recorded: &std::fs::Metadata) -> io::Result<()> {
  match (recorded.is_file(), recorded.len()) {
    (true, 1..=PAGE_BYTES) => Ok(()),
    _ => Err(io::Error::new(
      ErrorKind::InvalidData,
      "Calculator must be a regular file that fits in one user code page",
    )),
  }
}

fn opened_regular(file: &std::fs::File) -> io::Result<()> {
  let opened = console_operating_system_files_local::metadata(file)?;

  (opened.is_file())
    .then_some(())
    .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Calculator must be a regular file"))
}

fn read_page(file: std::fs::File) -> io::Result<Vec<u8>> {
  let mut bytes = Vec::new();
  let mut input = BufReader::new(file.take(PAGE_BYTES.within_limits_add(1)));

  for byte in input.by_ref().bytes() {
    let read = byte?;
    bytes.push(read);
  }

  match (bytes.as_slice(), input.get_ref().limit()) {
    ([_, ..], 1..) => Ok(bytes),
    ([], _) | (_, 0) => Err(io::Error::new(
      ErrorKind::InvalidData,
      "Calculator must fit in one user code page",
    )),
  }
}

fn read_calculator(system: &Path, files: &mut impl BuildTools) -> io::Result<Vec<u8>> {
  let path = system.join("calculator");

  let candidate = calculator_file(files, &path, system)?;
  let recorded = match candidate {
    CalculatorFile::Missing => return Ok(Vec::new()),
    CalculatorFile::Present(metadata) => metadata,
  };

  read_recorded(files, &path, recorded)
}

fn read_recorded(
  files: &mut impl BuildTools,
  path: &Path,
  recorded: std::fs::Metadata,
) -> io::Result<Vec<u8>> {
  page_file(&recorded)?;
  let file = files.open(path)?;
  opened_regular(&file)?;

  read_page(file)
}

#[must_use = "this effect does nothing until it is run"]
fn write_artifact<'artifact, Dependency: BuildTools>(
  at: &'artifact Path,
  bytes: &'artifact [u8],
) -> impl Effect<(), io::Error, Dependency> + 'artifact {
  move |tools: &mut Dependency| tools.write(at, bytes)
}

fn write_program(compiler: Compiler<'_>, source: ProgramSource) -> io::Result<()> {
  let binary = source.image.with_extension("bin");
  let image = LocalBuildTools::run(renderer::build(compiler, source))?;
  let program = renderer::program(&image, compiler.target)?;
  LocalBuildTools::run(write_artifact(&binary, program))
}

fn embed_programs(
  output: &Path,
  triple: &str,
  compiler: Option<&std::ffi::OsStr>,
) -> io::Result<()> {
  let target = NativeTarget::select(triple)?;
  let rustc = compiler.ok_or_else(|| io::Error::other("missing RUSTC"))?;
  compile_programs(output, Compiler { rustc, target })
}

fn compile_programs(output: &Path, compiler: Compiler<'_>) -> io::Result<()> {
  println!("cargo:rerun-if-changed=native-browser");
  println!("cargo:rerun-if-changed=../console-core-arithmetic/src/operations.rs");
  println!("cargo:rerun-if-changed=native-storage");
  println!(
    "cargo:rerun-if-changed=../console-operating-system-consoleos-interprocess-communication/src/system_call/wire.rs"
  );
  println!(
    "cargo:rerun-if-changed=../console-operating-system-consoleos-interprocess-communication/src/block/driver/wire.rs"
  );
  println!(
    "cargo:rerun-if-changed=../console-operating-system-consoleos/src/publication/format.rs"
  );
  println!("cargo:rerun-if-changed=../console-core-checksums/src/fnv1a.rs");

  let programs = [
    ProgramSource {
      file: "native-browser/renderer.rs",
      image: output.join("native-renderer.efi"),
    },
    ProgramSource {
      file: "native-storage/service.rs",
      image: output.join("native-storage.efi"),
    },
    ProgramSource {
      file: "native-storage/block_driver.rs",
      image: output.join("native-block-driver.efi"),
    },
    ProgramSource {
      file: "native-storage/filesystem.rs",
      image: output.join("native-filesystem.efi"),
    },
    ProgramSource {
      file: "native-storage/network.rs",
      image: output.join("native-network.efi"),
    },
    ProgramSource {
      file: "native-storage/link.rs",
      image: output.join("native-link.efi"),
    },
  ];

  for source in programs {
    write_program(compiler, source)?;
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "This build script owns the Cargo target, compiler, output directory and optional calculator system path. It reads them together before building either program."
  )
)]
fn main() -> io::Result<()> {
  println!("cargo:rerun-if-env-changed=CONSOLE_SYSTEM");
  println!("cargo:rustc-check-cfg=cfg(console_generation)");

  let target = env::var("CARGO_CFG_TARGET_OS").map_err(io::Error::other)?;
  let triple = env::var("TARGET").map_err(io::Error::other)?;
  let compiler = env::var_os("RUSTC");
  let system = env::var_os("CONSOLE_SYSTEM");
  let output_directory =
    env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing OUT_DIR"))?;
  let output = PathBuf::from(output_directory);

  match target.as_str() {
    "uefi" => embed_programs(&output, &triple, compiler.as_deref())?,
    _host => {}
  }

  match system {
    Some(path) => embed_calculator(&output, Path::new(&path)),
    None => Ok(()),
  }
}

fn embed_calculator(output: &Path, system: &Path) -> io::Result<()> {
  println!("cargo:rerun-if-changed={}", system.display());

  let payload = LocalBuildTools::run(calculator_payload(system))?;
  LocalBuildTools::run(write_artifact(&output.join("calculator.bin"), &payload))?;
  println!("cargo:rustc-cfg=console_generation");
  Ok(())
}
