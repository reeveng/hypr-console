//! Extracts a flat, position-independent user program from the Rust-linked image.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::Path;
use std::process::{Command, ExitStatus};

use console_core_atomic_writes::{LocalFiles, publish};
use console_core_bounded_reads::{ReadError, bytes, run};
use console_core_external_programs::command_for;
use console_program_lifetime::Effect;

pub trait BuildTools {
  fn metadata(&mut self, at: &Path) -> io::Result<Metadata>;

  fn open(&mut self, at: &Path) -> io::Result<File>;

  fn write(&mut self, at: &Path, bytes: &[u8]) -> io::Result<()>;

  fn compile(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

pub struct LocalBuildTools;

impl LocalBuildTools {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self)
  }
}

impl BuildTools for LocalBuildTools {
  fn metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    console_operating_system_files::path_metadata(at)
  }

  fn open(&mut self, at: &Path) -> io::Result<File> {
    console_operating_system_files::open_read_only(at)
  }

  fn write(&mut self, at: &Path, bytes: &[u8]) -> io::Result<()> {
    LocalFiles::run(publish(at, bytes)).map_err(io::Error::other)
  }

  fn compile(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    console_program_lifetime::wait_for_exit().run(command)
  }
}

const PAGE_BYTES: u32 = 4096;
const MAX_IMAGE_BYTES: u32 = 16 * 1024 * 1024;

#[must_use = "this effect does nothing until it is run"]
pub fn build<'build, Dependency: BuildTools>(
  output: &'build Path,
  rust_compiler: &'build OsStr,
) -> impl Effect<Vec<u8>, io::Error, Dependency> + 'build {
  move |tools: &mut Dependency| build_image(output, rust_compiler, tools)
}

fn build_image(
  output: &Path,
  rust_compiler: &OsStr,
  tools: &mut impl BuildTools,
) -> io::Result<Vec<u8>> {
  let image_path = output.join("native-renderer.efi");
  let Ok(mut command) = command_for(rust_compiler);
  command
    .args([
      "--target=x86_64-unknown-uefi",
      "--edition=2024",
      "-Copt-level=s",
      "-Cpanic=abort",
      "-Cno-redzone=yes",
      "-Cforce-unwind-tables=no",
      "-Clink-arg=/merge:.rdata=.text",
      "-Clink-arg=/Brepro",
      "native-browser/renderer.rs",
      "-o",
    ])
    .arg(&image_path);
  let status = tools.compile(&mut command)?;

  match status.code() {
    Some(0) => {
      let file = tools.open(&image_path)?;
      run(file, bytes(MAX_IMAGE_BYTES)).map_err(|fault| match fault {
        ReadError::TooLong { .. } => io::Error::from(ErrorKind::FileTooLarge),
        ReadError::Io(_) | ReadError::NotUtf8(_) => io::Error::from(fault),
      })
    }
    Some(1.. | ..=-1) | None => Err(io::Error::other(
      "could not compile the native browser renderer",
    )),
  }
}

pub struct InvalidProgram;

impl From<InvalidProgram> for io::Error {
  fn from(_error: InvalidProgram) -> Self {
    Self::new(
      ErrorKind::InvalidData,
      "native renderer must be a single position-independent code page",
    )
  }
}

fn split(bytes: &[u8], position: u32) -> Result<(&[u8], &[u8]), InvalidProgram> {
  match position.try_into() {
    Ok(index) => bytes.split_at_checked(index).ok_or(InvalidProgram),
    Err(_) => Err(InvalidProgram),
  }
}

fn word(bytes: &[u8], offset: u32) -> Result<u16, InvalidProgram> {
  let (_, tail) = split(bytes, offset)?;
  let field = tail.first_chunk().ok_or(InvalidProgram)?;
  Ok(u16::from_le_bytes(*field))
}

fn dword(bytes: &[u8], offset: u32) -> Result<u32, InvalidProgram> {
  let (_, tail) = split(bytes, offset)?;
  let field = tail.first_chunk().ok_or(InvalidProgram)?;
  Ok(u32::from_le_bytes(*field))
}

pub fn program(image: &[u8]) -> Result<&[u8], InvalidProgram> {
  let pe_offset = dword(image, 0x3c)?;
  let (_, pe) = split(image, pe_offset)?;
  let (signature, _) = split(pe, 6)?;

  match signature {
    b"PE\0\0\x64\x86" => {}
    _ => return Err(InvalidProgram),
  }

  let sections = word(pe, 6)?;
  let optional_len = word(pe, 20)?;
  let (_, headers) = split(pe, 24)?;
  let (optional, table) = split(headers, u32::from(optional_len))?;
  let magic = word(optional, 0)?;
  let import_size = dword(optional, 120)?;

  match (magic, import_size) {
    (0x20b, 0) => {}
    _ => return Err(InvalidProgram),
  }

  let entry = dword(optional, 16)?;
  let mut code = None;
  let mut unwind = None;
  let mut relocations = None;
  let table_size = u32::from(sections).saturating_mul(40);
  let (section_table, _) = split(table, table_size)?;

  for header in section_table.chunks_exact(40) {
    let address = dword(header, 12)?;
    let size = dword(header, 8)?;
    let start = dword(header, 20)?;
    let declared_size = dword(header, 16)?;
    let flags = dword(header, 36)?;
    let (_, data) = split(image, start)?;
    let (contents, _) = split(data, size)?;

    let readable = size <= declared_size && flags & 0x8000_0000 == 0;

    (readable).then_some(()).ok_or(InvalidProgram)?;

    let (name, _) = split(header, 8)?;

    match name {
      b".text\0\0\0" => {
        let matches_entry = address == entry && (1..=PAGE_BYTES).contains(&size);

        match (code, bool::then_some(matches_entry, ())) {
          (None, Some(())) => code = Some(contents),
          _ => return Err(InvalidProgram),
        }
      }
      b".eh_fram" => {
        let end = address.checked_add(size).ok_or(InvalidProgram)?;
        let previous = unwind.replace(address..end);
        previous.map_or(Ok(()), |_| Err(InvalidProgram))?;
      }
      b".reloc\0\0" => {
        let previous = relocations.replace(contents);
        previous.map_or(Ok(()), |_| Err(InvalidProgram))?;
      }
      _ => return Err(InvalidProgram),
    }
  }

  match (relocations, unwind) {
    (Some(blocks), Some(range)) => check_relocations(blocks, range)?,
    (Some(_), None) => return Err(InvalidProgram),
    (None, _) => {}
  }

  code.ok_or(InvalidProgram)
}

fn check_relocations(mut blocks: &[u8], unwind: Range<u32>) -> Result<(), InvalidProgram> {
  for _header in blocks.chunks(8) {
    match blocks {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let page = dword(blocks, 0)?;
    let length = dword(blocks, 4)?;
    let (block, remaining) = split(blocks, length)?;
    let (_, payload) = split(block, 8)?;
    let entries = payload.chunks_exact(2);

    match entries.remainder() {
      [] => {}
      [_, ..] => return Err(InvalidProgram),
    }

    for entry in entries {
      let value = word(entry, 0)?;

      match value.wrapping_shr(12) {
        0 => {}
        _ => check_relocation(page, value, &unwind)?,
      }
    }

    blocks = remaining;
  }

  Ok(())
}

fn check_relocation(page: u32, entry: u16, unwind: &Range<u32>) -> Result<(), InvalidProgram> {
  let address = page
    .checked_add(u32::from(entry & 0xfff))
    .ok_or(InvalidProgram)?;

  match Membership::from(unwind.contains(&address)) {
    Membership::Included => Ok(()),
    Membership::Excluded => Err(InvalidProgram),
  }
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
