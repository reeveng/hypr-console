//! Bounded file reads through a service supplied by the caller.

use std::io;
use std::path::Path;
use std::str::FromStr;

use crate::{Effect, LocalFiles, MAX_TEXT_BYTES, Stored, Unread, bytes_up_to};
use console_core_never::Never;

pub trait Reader {
  #[doc = "Read up to the requested number of bytes, stopping at EOF if it comes first."]
  fn bytes_up_to(&mut self, at: &Path, limit: u64) -> io::Result<Vec<u8>>;
}

impl Reader for LocalFiles {
  fn bytes_up_to(&mut self, at: &Path, limit: u64) -> io::Result<Vec<u8>> {
    bytes_up_to(at, limit)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read<FileReader: Reader>(at: &Path) -> impl Effect<Stored, Never, FileReader> {
  move |files: &mut FileReader| {
    Ok(match read_text(at).run(files) {
      Ok(text) => Stored::Text(text),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => Stored::Absent,
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          Stored::Failed(fault.to_string())
        }
      },
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_text<FileReader: Reader>(at: &Path) -> impl Effect<String, io::Error, FileReader> {
  read_bounded_text(at, MAX_TEXT_BYTES)
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_bounded_text<FileReader: Reader>(
  at: &Path,
  limit: u32,
) -> impl Effect<String, io::Error, FileReader> {
  move |files: &mut FileReader| {
    let bytes = read_bounded_bytes(at, limit).run(files)?;

    String::from_utf8(bytes).map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_bytes<FileReader: Reader>(at: &Path) -> impl Effect<Vec<u8>, io::Error, FileReader> {
  read_bounded_bytes(at, MAX_TEXT_BYTES)
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_bounded_bytes<FileReader: Reader>(
  at: &Path,
  limit: u32,
) -> impl Effect<Vec<u8>, io::Error, FileReader> {
  move |files: &mut FileReader| {
    let budget = u64::from(limit);
    let probe = budget.checked_add(1).ok_or(io::ErrorKind::FileTooLarge)?;
    let bytes = files.bytes_up_to(at, probe)?;
    let length = u64::try_from(bytes.len()).map_err(|_too_wide| io::ErrorKind::FileTooLarge)?;

    match length.cmp(&budget) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => Ok(bytes),
      std::cmp::Ordering::Greater => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn read_prefix<FileReader: Reader>(
  at: &Path,
  limit: u32,
) -> impl Effect<Vec<u8>, io::Error, FileReader> {
  move |files: &mut FileReader| files.bytes_up_to(at, u64::from(limit))
}

#[must_use = "this effect does nothing until it is run"]
pub fn text_or_empty<FileReader: Reader>(at: &Path) -> impl Effect<String, Unread, FileReader> {
  move |files: &mut FileReader| {
    let Ok(stored) = read(at).run(files);

    match stored {
      Stored::Text(text) => Ok(text),
      Stored::Absent => Ok(String::new()),
      Stored::Failed(fault) => Err(Unread(at.to_path_buf(), fault)),
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn number<Number: FromStr, FileReader: Reader>(
  at: &Path,
) -> impl Effect<Option<Number>, Never, FileReader> {
  move |files: &mut FileReader| {
    let Ok(stored) = read(at).run(files);
    let Ok(text) = stored.text();

    Ok(match text.map(|said| said.trim().parse::<Number>()) {
      Some(Ok(number)) => Some(number),
      None => None,
      Some(Err(_not_a_number)) => None,
    })
  }
}
