//! Extracts a flat, position-independent user program from the Rust-linked image.

use console_core_arithmetic::WithinLimitsMultiply;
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
    effect.provide_service(Self).run(&mut ())
  }
}

impl BuildTools for LocalBuildTools {
  fn metadata(&mut self, at: &Path) -> io::Result<Metadata> {
    console_operating_system_files_local::path_metadata(at)
  }

  fn open(&mut self, at: &Path) -> io::Result<File> {
    console_operating_system_files_local::open_read_only(at)
  }

  fn write(&mut self, at: &Path, bytes: &[u8]) -> io::Result<()> {
    LocalFiles::run(publish(at, bytes)).map_err(io::Error::other)
  }

  fn compile(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    console_program_lifetime::wait_for_exit().run(command)
  }
}

pub enum ProgramSource {
  Renderer,
  #[cfg(feature = "native-task-scheduling")]
  Storage,
}

const PAGE_BYTES: u32 = 4096;
const MAX_IMAGE_BYTES: u32 = 16 * 1024 * 1024;

#[must_use = "this effect does nothing until it is run"]
pub fn build<'build, Dependency: BuildTools>(
  output: &'build Path,
  rust_compiler: &'build OsStr,
  program: ProgramSource,
) -> impl Effect<Vec<u8>, io::Error, Dependency> + 'build {
  move |tools: &mut Dependency| build_image(output, rust_compiler, program, tools)
}

fn compiled_image(tools: &mut impl BuildTools, image_path: &Path) -> io::Result<Vec<u8>> {
  let file = tools.open(image_path)?;

  run(file, bytes(MAX_IMAGE_BYTES)).map_err(|fault| match fault {
    ReadError::TooLong { .. } => io::Error::from(ErrorKind::FileTooLarge),
    ReadError::Io(_) | ReadError::NotUtf8(_) => io::Error::from(fault),
  })
}

fn build_image(
  output: &Path,
  rust_compiler: &OsStr,
  program: ProgramSource,
  tools: &mut impl BuildTools,
) -> io::Result<Vec<u8>> {
  let (source, image_path) = match program {
    ProgramSource::Renderer => (
      "native-browser/renderer.rs",
      output.join("native-renderer.efi"),
    ),
    #[cfg(feature = "native-task-scheduling")]
    ProgramSource::Storage => (
      "native-storage/service.rs",
      output.join("native-storage.efi"),
    ),
  };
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
      source,
      "-o",
    ])
    .arg(&image_path);
  let status = tools.compile(&mut command)?;

  match status.code() {
    Some(0) => compiled_image(tools, &image_path),
    Some(1.. | ..=-1) | None => Err(io::Error::other(
      "could not compile the native user program",
    )),
  }
}

pub struct InvalidProgram;

impl From<InvalidProgram> for io::Error {
  fn from(_error: InvalidProgram) -> Self {
    Self::new(
      ErrorKind::InvalidData,
      "native user program must be a single position-independent code page",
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

fn pe_start(image: &[u8]) -> Result<&[u8], InvalidProgram> {
  let pe_offset = dword(image, 0x3c)?;
  let (_, pe) = split(image, pe_offset)?;
  let (signature, _) = split(pe, 6)?;

  match signature {
    b"PE\0\0\x64\x86" => Ok(pe),
    _ => Err(InvalidProgram),
  }
}

fn optional_parts(pe: &[u8]) -> Result<(&[u8], &[u8]), InvalidProgram> {
  let optional_len = word(pe, 20)?;
  let (_, headers) = split(pe, 24)?;

  split(headers, u32::from(optional_len))
}

fn pe64(optional: &[u8]) -> Result<u32, InvalidProgram> {
  let magic = word(optional, 0)?;
  let import_size = dword(optional, 120)?;

  match (magic, import_size) {
    (0x20b, 0) => dword(optional, 16),
    _ => Err(InvalidProgram),
  }
}

struct SectionFields {
  address: u32,
  size: u32,
  start: u32,
  declared_size: u32,
  flags: u32,
}

fn section_fields(header: &[u8]) -> Result<SectionFields, InvalidProgram> {
  let address = dword(header, 12)?;
  let size = dword(header, 8)?;
  let start = dword(header, 20)?;
  let declared_size = dword(header, 16)?;
  let flags = dword(header, 36)?;

  Ok(SectionFields {
    address,
    size,
    start,
    declared_size,
    flags,
  })
}

fn section_bytes<'image>(
  image: &'image [u8],
  fields: &SectionFields,
) -> Result<&'image [u8], InvalidProgram> {
  let (_, data) = split(image, fields.start)?;
  let (contents, _) = split(data, fields.size)?;

  match (
    fields.size <= fields.declared_size,
    fields.flags & 0x8000_0000,
  ) {
    (true, 0) => Ok(contents),
    _ => Err(InvalidProgram),
  }
}

struct Found<'image> {
  code: Option<&'image [u8]>,
  unwind: Option<Range<u32>>,
  relocations: Option<&'image [u8]>,
}

fn take_text<'image>(
  code: &mut Option<&'image [u8]>,
  fields: &SectionFields,
  entry: u32,
  contents: &'image [u8],
) -> Result<(), InvalidProgram> {
  match (code.as_ref(), fields.address == entry, fields.size) {
    (None, true, 1..=PAGE_BYTES) => {
      *code = Some(contents);

      Ok(())
    }
    _ => Err(InvalidProgram),
  }
}

fn take_unwind(
  unwind: &mut Option<Range<u32>>,
  fields: &SectionFields,
) -> Result<(), InvalidProgram> {
  let end = fields
    .address
    .checked_add(fields.size)
    .ok_or(InvalidProgram)?;
  let previous = unwind.replace(fields.address..end);

  previous.map_or(Ok(()), |_| Err(InvalidProgram))
}

fn take_relocation<'image>(
  relocations: &mut Option<&'image [u8]>,
  contents: &'image [u8],
) -> Result<(), InvalidProgram> {
  let previous = relocations.replace(contents);

  previous.map_or(Ok(()), |_| Err(InvalidProgram))
}

fn store_section<'image>(
  header: &'image [u8],
  entry: u32,
  fields: &SectionFields,
  contents: &'image [u8],
  found: &mut Found<'image>,
) -> Result<(), InvalidProgram> {
  let (name, _) = split(header, 8)?;

  match name {
    b".text\0\0\0" => take_text(&mut found.code, fields, entry, contents),
    b".eh_fram" => take_unwind(&mut found.unwind, fields),
    b".reloc\0\0" => take_relocation(&mut found.relocations, contents),
    _ => Err(InvalidProgram),
  }
}

fn read_section<'image>(
  image: &'image [u8],
  entry: u32,
  header: &'image [u8],
  found: &mut Found<'image>,
) -> Result<(), InvalidProgram> {
  let fields = section_fields(header)?;
  let contents = section_bytes(image, &fields)?;

  store_section(header, entry, &fields, contents, found)
}

fn sections_of<'image>(
  image: &'image [u8],
  entry: u32,
  sections: u16,
  table: &'image [u8],
) -> Result<Found<'image>, InvalidProgram> {
  let mut found = Found {
    code: None,
    unwind: None,
    relocations: None,
  };
  let table_size = u32::from(sections).within_limits_multiply(40);
  let (section_table, _) = split(table, table_size)?;

  for header in section_table.chunks_exact(40) {
    read_section(image, entry, header, &mut found)?;
  }

  Ok(found)
}

fn finish_program(found: Found<'_>) -> Result<&[u8], InvalidProgram> {
  match (found.relocations, found.unwind) {
    (Some(blocks), Some(range)) => check_relocations(blocks, range)?,
    (Some(_), None) => return Err(InvalidProgram),
    (None, _) => {}
  }

  found.code.ok_or(InvalidProgram)
}

pub fn program(image: &[u8]) -> Result<&[u8], InvalidProgram> {
  let pe = pe_start(image)?;
  let sections = word(pe, 6)?;
  let (optional, table) = optional_parts(pe)?;
  let entry = pe64(optional)?;

  let found = sections_of(image, entry, sections, table)?;

  finish_program(found)
}

struct RelocationBlock<'a> {
  page: u32,
  payload: &'a [u8],
  remaining: &'a [u8],
}

fn next_block(blocks: &[u8]) -> Result<Option<RelocationBlock<'_>>, InvalidProgram> {
  match blocks {
    [] => return Ok(None),
    [_, ..] => {}
  }

  read_block(blocks).map(Some)
}

fn read_block(blocks: &[u8]) -> Result<RelocationBlock<'_>, InvalidProgram> {
  let page = dword(blocks, 0)?;
  let length = dword(blocks, 4)?;
  let (block, remaining) = split(blocks, length)?;
  let (_, payload) = split(block, 8)?;

  Ok(RelocationBlock {
    page,
    payload,
    remaining,
  })
}

fn check_entry(page: u32, entry: &[u8], unwind: &Range<u32>) -> Result<(), InvalidProgram> {
  let value = word(entry, 0)?;

  match value.wrapping_shr(12) {
    0 => Ok(()),
    _ => check_relocation(page, value, unwind),
  }
}

fn check_entries(page: u32, payload: &[u8], unwind: &Range<u32>) -> Result<(), InvalidProgram> {
  let entries = payload.chunks_exact(2);

  match entries.remainder() {
    [] => {}
    [_, ..] => return Err(InvalidProgram),
  }

  for entry in entries {
    check_entry(page, entry, unwind)?;
  }

  Ok(())
}

fn check_relocations(mut blocks: &[u8], unwind: Range<u32>) -> Result<(), InvalidProgram> {
  for _header in blocks.chunks(8) {
    let next = next_block(blocks)?;

    match next {
      None => return Ok(()),
      Some(block) => {
        check_entries(block.page, block.payload, &unwind)?;
        blocks = block.remaining;
      }
    }
  }

  Ok(())
}

fn check_relocation(page: u32, entry: u16, unwind: &Range<u32>) -> Result<(), InvalidProgram> {
  let address = page
    .checked_add(u32::from(entry & 0xfff))
    .ok_or(InvalidProgram)?;

  console_core_arithmetic::checked_in(address, unwind.clone())
    .map(|_| ())
    .map_err(|_| InvalidProgram)
}
