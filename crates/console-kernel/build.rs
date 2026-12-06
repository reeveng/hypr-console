//! Builds the native renderer and embeds Calculator when given a system directory.

mod renderer;

use std::env;
use std::io::{self, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use console_program_lifetime::Effect;
use renderer::{BuildTools, LocalBuildTools};

const PAGE_BYTES: u64 = 4096;

#[must_use]
fn calculator_payload<Dependency: BuildTools>(
  system: &Path,
) -> impl Effect<Vec<u8>, io::Error, Dependency> {
  move |files: &mut Dependency| read_calculator(system, files)
}

fn read_calculator(system: &Path, files: &mut impl BuildTools) -> io::Result<Vec<u8>> {
  let path = system.join("calculator");
  let recorded = match files.metadata(&path) {
    Ok(metadata) => metadata,
    Err(error) => {
      let optional = error.kind() == ErrorKind::NotFound
        && files
          .metadata(system)
          .is_ok_and(|metadata| metadata.is_dir());

      return match optional.then_some(()) {
        Some(()) => Ok(Vec::new()),
        None => Err(error),
      };
    }
  };
  let regular_page = recorded.is_file() && (1..=PAGE_BYTES).contains(&recorded.len());

  match bool::then_some(regular_page, ()) {
    Some(()) => {}
    None => {
      return Err(io::Error::new(
        ErrorKind::InvalidData,
        "Calculator must be a regular file that fits in one user code page",
      ));
    }
  }

  let file = files.open(&path)?;
  let opened = file.metadata()?;

  match bool::then_some(opened.is_file(), ()) {
    Some(()) => {}
    None => {
      return Err(io::Error::new(
        ErrorKind::InvalidData,
        "Calculator must be a regular file",
      ));
    }
  }

  let mut bytes = Vec::new();
  let mut input = BufReader::new(file.take(PAGE_BYTES.saturating_add(1)));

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

#[must_use]
fn write_artifact<'artifact, Dependency: BuildTools>(
  at: &'artifact Path,
  bytes: &'artifact [u8],
) -> impl Effect<(), io::Error, Dependency> + 'artifact {
  move |tools: &mut Dependency| tools.write(at, bytes)
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "the kernel build owns CONSOLE_SYSTEM and Cargo supplies OUT_DIR, CARGO_CFG_TARGET_OS, and RUSTC"
  )
)]
fn main() -> io::Result<()> {
  println!("cargo:rerun-if-env-changed=CONSOLE_SYSTEM");
  println!("cargo:rustc-check-cfg=cfg(console_generation)");

  let output_directory =
    env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing OUT_DIR"))?;
  let output = PathBuf::from(output_directory);

  match env::var("CARGO_CFG_TARGET_OS").as_deref() {
    Ok("uefi") => {
      let rustc = env::var_os("RUSTC").ok_or_else(|| io::Error::other("missing RUSTC"))?;
      println!("cargo:rerun-if-changed=native-browser");
      let image = LocalBuildTools::run(renderer::build(&output, &rustc))?;
      let program = renderer::program(&image)?;
      LocalBuildTools::run(write_artifact(&output.join("native-renderer.bin"), program))?;
    }
    Ok(_hosted) => {}
    Err(error) => return Err(io::Error::other(error.to_string())),
  }

  let system = {
    let optional_system = env::var_os("CONSOLE_SYSTEM").map(PathBuf::from);

    match optional_system {
      Some(matched_system) => matched_system,
      ::core::option::Option::None => return Ok(()),
    }
  };

  println!("cargo:rerun-if-changed={}", system.display());

  let payload = LocalBuildTools::run(calculator_payload(&system))?;
  LocalBuildTools::run(write_artifact(&output.join("calculator.bin"), &payload))?;
  println!("cargo:rustc-cfg=console_generation");
  Ok(())
}
