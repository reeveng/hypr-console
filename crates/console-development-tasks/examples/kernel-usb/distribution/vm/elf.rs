//! Translate a single static ELF load segment into the disposable disk slot.
//! The kernel only reads the slot after a launcher request, so --elf can
//! replace it after restoring the machine without changing the saved image.
use super::{LocalFiles, Path, Result, disk, filesystem};
use console_core_bounded_reads::{bytes, run};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{checked_index, index};
use std::io::Read;

const SLOT: u16 = 64 * 512;
const CODE: u64 = 0x4000_0000_0000;
const MAGIC: &[u8; 8] = b"COSTEST1";
const ELF_FORMAT: &str = "expected a static x86-64 ELF with one program header";
const LOAD_FORMAT: &str = "expected one read-execute PT_LOAD at 0x400000000000";
const PAGE_LIMIT: &str = "ELF entry and all code must fit in one 4096-byte page without BSS";

pub(super) fn signature(data: &[u8]) -> std::result::Result<Equality, Never> {
  let Ok(start) = index(SLOT);
  let header = data.get(start..).and_then(<[u8]>::first_chunk);
  Ok(Equality::from(header == Some(MAGIC)))
}

fn word(source: &[u8], start: u16) -> Result<u64> {
  let Ok(offset) = index(start);
  let raw = source
    .get(offset..)
    .and_then(<[u8]>::first_chunk)
    .ok_or("truncated ELF")?;
  Ok(u64::from_le_bytes(*raw))
}

fn program_header(file: &[u8]) -> Result<&[u8; 56]> {
  file
    .starts_with(b"\x7fELF\x02\x01\x01")
    .then_some(())
    .ok_or(ELF_FORMAT)?;
  let machine = file.get(16..24).ok_or("truncated ELF")?;
  (machine == [2, 0, 62, 0, 1, 0, 0, 0])
    .then_some(())
    .ok_or(ELF_FORMAT)?;
  let sizes = file.get(52..58).ok_or("truncated ELF")?;
  (sizes == [64, 0, 56, 0, 1, 0])
    .then_some(())
    .ok_or(ELF_FORMAT)?;
  load_header(file)
}

fn load_header(file: &[u8]) -> Result<&[u8; 56]> {
  let offset = word(file, 32)?;
  (offset >= 64).then_some(()).ok_or(LOAD_FORMAT)?;
  let table = checked_index(offset)?;
  let header = file
    .get(table..)
    .and_then(<[u8]>::first_chunk::<56>)
    .ok_or("truncated ELF")?;
  header
    .starts_with(&[1, 0, 0, 0, 5, 0, 0, 0])
    .then_some(())
    .ok_or(LOAD_FORMAT)?;
  Ok(header)
}

fn entry_offset(file: &[u8], header: &[u8; 56], size: u64) -> Result<u16> {
  let address = word(header, 16)?;
  (address == CODE).then_some(()).ok_or(LOAD_FORMAT)?;
  let entry = word(file, 24)?;
  let offset = entry.checked_sub(CODE).ok_or("ELF entry precedes code")?;
  (offset < size).then_some(()).ok_or(PAGE_LIMIT)?;
  u16::try_from(offset).map_err(From::from)
}

fn code_page<'a>(file: &'a [u8], header: &[u8; 56], size: u64) -> Result<&'a [u8]> {
  let memory = word(header, 40)?;
  (memory == size).then_some(()).ok_or(PAGE_LIMIT)?;
  let start = word(header, 8)?;
  let offset = checked_index(start)?;
  let length = checked_index(size)?;
  file
    .get(offset..)
    .and_then(|tail| tail.get(..length))
    .ok_or_else(|| super::Failure::from("truncated ELF segment"))
}

fn segment(file: &[u8]) -> Result<(&[u8], u16)> {
  let header = program_header(file)?;
  let size = word(header, 32)?;
  (size <= 4096).then_some(()).ok_or(PAGE_LIMIT)?;
  let entry = entry_offset(file, header, size)?;
  let code = code_page(file, header, size)?;
  Ok((code, entry))
}

fn write_slot(data: &mut [u8], code: &[u8], entry: u16) -> Result<()> {
  let size = u16::try_from(code.len())?;
  let Ok(start) = index(SLOT);
  let slot = data
    .get_mut(start..)
    .and_then(|tail| tail.get_mut(..4608))
    .ok_or("missing native test slot")?;
  slot.fill(0);
  disk::put(slot, 0, MAGIC)?;
  disk::put(slot, 8, &size.to_le_bytes())?;
  disk::put(slot, 10, &entry.to_le_bytes())?;
  disk::put(slot, 512, code)
}

pub(super) fn install(data: &mut [u8], path: &Path) -> Result<()> {
  const LIMIT: u64 = 1_048_576;
  let file = LocalFiles::run(filesystem::open_read_only(path))?;
  let capacity = u32::try_from(LIMIT)?;
  let image = run(file.take(LIMIT), bytes(capacity))?;
  let (code, entry) = segment(&image)?;
  write_slot(data, code, entry)?;
  println!("Native test {} ({} bytes)", path.display(), code.len());
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{CODE, Equality, Result, disk, install, segment, signature};
  const SLOT: usize = super::SLOT as usize;
  use crate::distribution::scratch;
  use std::fs;

  fn fixture() -> Result<Vec<u8>> {
    let mut image = vec![0; 128];
    disk::put(&mut image, 0, b"\x7fELF\x02\x01\x01")?;
    disk::put(&mut image, 16, &[2, 0, 62, 0, 1, 0, 0, 0])?;
    disk::put(&mut image, 24, &(CODE + 1).to_le_bytes())?;
    disk::put(&mut image, 32, &64_u64.to_le_bytes())?;
    disk::put(&mut image, 52, &[64, 0, 56, 0, 1, 0])?;
    disk::put(&mut image, 64, &[1, 0, 0, 0, 5, 0, 0, 0])?;
    disk::put(&mut image, 72, &120_u64.to_le_bytes())?;
    disk::put(&mut image, 80, &CODE.to_le_bytes())?;
    disk::put(&mut image, 96, &8_u64.to_le_bytes())?;
    disk::put(&mut image, 104, &8_u64.to_le_bytes())?;
    disk::put(&mut image, 120, b"12345678")?;
    Ok(image)
  }

  #[test]
  fn rejects_invalid_programs_before_boot() -> Result<()> {
    let file = fixture()?;
    for end in 0..file.len() {
      assert!(segment(&file[..end]).is_err());
    }
    for (offset, value) in [
      (0, 0),
      (4, 1),
      (5, 2),
      (16, 3),
      (18, 3),
      (56, 2),
      (64, 2),
      (68, 7),
      (80, 1),
      (104, 9),
    ] {
      let mut bad = file.clone();
      disk::put(&mut bad, offset, &[value])?;
      assert!(segment(&bad).is_err());
    }
    for (offset, value) in [
      (24, CODE - 1),
      (24, CODE + 8),
      (32, u64::MAX),
      (72, u64::MAX),
    ] {
      let mut bad = file.clone();
      disk::put(&mut bad, offset, &value.to_le_bytes())?;
      assert!(segment(&bad).is_err());
    }
    let mut oversized = file;
    oversized.resize(120 + 4097, 0);
    for offset in [96, 104] {
      disk::put(&mut oversized, offset, &4097_u64.to_le_bytes())?;
    }
    assert!(segment(&oversized).is_err());
    Ok(())
  }

  #[test]
  fn installs_only_the_segment_and_entry_offset() -> Result<()> {
    scratch(|work| {
      let path = work.join("test.elf");
      fs::write(&path, fixture()?)?;
      let mut data = vec![0xff; SLOT + 9 * 512 + 1];
      assert_eq!(signature(&data)?, Equality::Unequal);
      install(&mut data, &path)?;
      assert_eq!(signature(&data)?, Equality::Equal);
      assert_eq!(&data[SLOT + 8..SLOT + 12], &[8, 0, 1, 0]);
      assert_eq!(&data[SLOT + 512..SLOT + 520], b"12345678");
      assert_eq!(data[SLOT - 1], 0xff);
      assert_eq!(data[SLOT + 9 * 512 - 1], 0);
      assert_eq!(data[SLOT + 9 * 512], 0xff);
      Ok(())
    })
  }
}
