//! One synchronous append per accepted record. The caller budgets CAPACITY
//! bytes of stack, including the line ending, and supplies bounded formatters.
//! The provider checks the grant, limits storage and enforces a write deadline.

use crate::{Effect, Record, Severity};
use console_core_effect_filesystem::{FileAppending, Opened, PlatformError, Version, append};
use console_core_never::Never;
use core::cmp::Ordering;
use core::fmt::{self, Write};

#[derive(Debug, PartialEq, Eq)]
pub enum FileOutcome {
  Filtered,
  Appended(Version),
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileFailure<E> {
  RecordTooLong,
  Formatting,
  Append(PlatformError<E>),
  WrongFile,
  UnchangedVersion,
}

#[doc = "An exclusive cursor for one granted document. Reopen after a conflict"]
#[doc = "or an uncertain write. The logger never retries a failed append."]
pub struct FileLogger<const CAPACITY: usize> {
  current: Opened,
  minimum: Severity,
}

impl<const CAPACITY: usize> FileLogger<CAPACITY> {
  pub fn new(document: Opened, minimum: Severity) -> Result<Self, Never> {
    Ok(Self {
      current: document,
      minimum,
    })
  }

  pub fn version(&self) -> Result<Version, Never> {
    Ok(self.current.version)
  }

  #[doc = "Format a single escaped line before contacting the filesystem."]
  #[doc = "Only a new version of the same file advances the cursor."]
  #[must_use = "writing the record is deferred until the effect runs"]
  pub fn record<P: FileAppending>(
    &mut self,
    record: Record<'_>,
  ) -> impl Effect<FileOutcome, FileFailure<P::Error>, P> {
    move |files: &mut P| {
      match record.severity.cmp(&self.minimum) {
        Ordering::Less => return Ok(FileOutcome::Filtered),
        Ordering::Equal | Ordering::Greater => {}
      }

      let mut bytes = [0; CAPACITY];
      let line = format_line(record, &mut bytes)?;
      let version = append(self.current, line)
        .run(files)
        .map_err(FileFailure::Append)?;
      self.confirm(version)
    }
  }

  fn confirm<E>(&mut self, version: Version) -> Result<FileOutcome, FileFailure<E>> {
    let previous = self.current.version;

    match (
      version.file.cmp(&previous.file),
      version.revision.cmp(&previous.revision),
    ) {
      (
        Ordering::Less | Ordering::Greater,
        Ordering::Less | Ordering::Equal | Ordering::Greater,
      ) => Err(FileFailure::WrongFile),
      (Ordering::Equal, Ordering::Equal) => Err(FileFailure::UnchangedVersion),
      (Ordering::Equal, Ordering::Less | Ordering::Greater) => {
        self.current.version = version;
        Ok(FileOutcome::Appended(version))
      }
    }
  }
}

enum Line<'a> {
  Room(&'a mut [u8]),
  Full,
}

impl Line<'_> {
  fn write_record(&mut self, record: Record<'_>) -> fmt::Result {
    write!(self, "{record}")?;
    self.push(b'\n')
  }

  fn push(&mut self, byte: u8) -> fmt::Result {
    let remaining = match self {
      Self::Room(remaining) => remaining,
      Self::Full => return Err(fmt::Error),
    };

    match core::mem::take(remaining).split_first_mut() {
      Some((next, rest)) => {
        *next = byte;
        *remaining = rest;
        Ok(())
      }
      None => {
        *self = Self::Full;
        Err(fmt::Error)
      }
    }
  }
}

impl Write for Line<'_> {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    for character in text.escape_debug() {
      let mut encoded = [0; 4];

      for byte in character.encode_utf8(&mut encoded).bytes() {
        self.push(byte)?;
      }
    }

    Ok(())
  }
}

fn format_line<'a, E, const CAPACITY: usize>(
  record: Record<'_>,
  bytes: &'a mut [u8; CAPACITY],
) -> Result<&'a [u8], FileFailure<E>> {
  let mut line = Line::Room(bytes);
  let result = line.write_record(record);

  match (line, result) {
    (Line::Full, Ok(()) | Err(fmt::Error)) => Err(FileFailure::RecordTooLong),
    (Line::Room(_), Err(fmt::Error)) => Err(FileFailure::Formatting),
    (Line::Room(room), Ok(())) => CAPACITY
      .checked_sub(room.len())
      .and_then(|length| bytes.get(..length))
      .ok_or(FileFailure::Formatting),
  }
}
