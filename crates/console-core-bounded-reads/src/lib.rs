//! A stream read to its end with a ceiling chosen by its caller.
//!
//! A socket reply, a bookmark import and a compressed image are different
//! formats with the same question at their door: how much may be read before
//! the input is refused? A `take(limit)` alone silently accepts a prefix.
//! Reading one extra byte distinguishes an input that fits exactly from one
//! that does not, without reading the rest of an oversized stream. The limit
//! is a byte count, including for text, and an invalid UTF-8 sequence is a fault.
//! Whole-stream reads cap the caller's budget at 128 MiB.
//! A read error is preserved; no partial buffer is returned as a complete input.
//! The caller also owns the wait: a socket's timeout is set before it is handed
//! in, because a generic reader has no deadline setting.
//!
//! A line reserves space for its delimiter before appending. Its fragments
//! survive temporary I/O failures. Clear it after consuming a complete line.

use console_core_arithmetic::WithinLimitsAdd;
use std::io::{self, BufRead, Read};
use std::string::FromUtf8Error;

use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::{fitted, fixed_index, index};

const MAX_READ_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PROBE_BYTES: u64 = MAX_READ_BYTES + 1;

pub use console_core_state_machine::portable::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinePart {
  Partial,
  Complete,
  End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
  Required,
  OptionalAtEof,
}

pub struct Line {
  limit: u32,
  ending: LineEnding,
  bytes: Vec<u8>,
}

impl Line {
  pub fn new(limit: u32, ending: LineEnding) -> Result<Self, Never> {
    Ok(Self {
      limit,
      ending,
      bytes: Vec::new(),
    })
  }

  pub fn bytes(&self) -> Result<&[u8], Never> {
    Ok(&self.bytes)
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.bytes.clear();

    Ok(())
  }

  pub fn read_part<Reader: BufRead + ?Sized>(
    &mut self,
  ) -> impl Effect<LinePart, ReadError, Reader> {
    move |input: &mut Reader| self.read_fragment(input)
  }

  fn read_fragment(
    &mut self,
    input: &mut (impl BufRead + ?Sized),
  ) -> Result<LinePart, ReadError> {
    let available = input.fill_buf().map_err(ReadError::Io)?;

    match available {
      [] => self.at_eof(),
      [_, ..] => {
        let (consumed, part) = self.append_fragment(available)?;
        let Ok(stop) = index(consumed);
        input.consume(stop);
        Ok(part)
      }
    }
  }

  fn at_eof(&self) -> Result<LinePart, ReadError> {
    match (self.bytes.as_slice(), self.ending) {
      ([], _) => Ok(LinePart::End),
      ([_, ..], LineEnding::OptionalAtEof) => Ok(LinePart::Complete),
      ([_, ..], LineEnding::Required) => {
        Err(ReadError::Io(io::Error::from(io::ErrorKind::UnexpectedEof)))
      }
    }
  }

  fn append_fragment(&mut self, available: &[u8]) -> Result<(u64, LinePart), ReadError> {
    let Ok((incoming, part)) = Self::read_incoming(available);
    let Ok(total) = fixed_index(self.bytes.len());
    let too_long = ReadError::TooLong { limit: self.limit };

    match total
      .within_limits_add(incoming)
      .cmp(&u64::from(self.limit))
    {
      std::cmp::Ordering::Less => {}
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => return Err(too_long),
    }

    let Ok(stop) = index(incoming);
    let data = available.get(..stop).ok_or(too_long)?;
    self.bytes.extend_from_slice(data);

    let consumed = match part {
      LinePart::Complete => incoming.within_limits_add(1),
      LinePart::Partial | LinePart::End => incoming,
    };

    Ok((consumed, part))
  }

  fn read_incoming(available: &[u8]) -> core::result::Result<(u64, LinePart), Never> {
    Ok(match available.iter().position(|byte| *byte == b'\n') {
      Some(end) => {
        let Ok(size) = fixed_index(end);

        (size, LinePart::Complete)
      }
      None => {
        let Ok(size) = fixed_index(available.len());

        (size, LinePart::Partial)
      }
    })
  }

  pub fn read<Reader: BufRead + ?Sized>(
    &mut self,
  ) -> impl Effect<Option<&[u8]>, ReadError, Reader> {
    move |input: &mut Reader| {
      let line = self;
      line.read_line(input)
    }
  }

  fn read_line(
    &mut self,
    input: &mut (impl BufRead + ?Sized),
  ) -> Result<Option<&[u8]>, ReadError> {
    for _ in 0..=self.limit {
      let part = self.read_fragment(input)?;

      match part {
        LinePart::Partial => {}
        LinePart::Complete => return Ok(Some(&self.bytes)),
        LinePart::End => return Ok(None),
      }
    }

    Err(ReadError::TooLong { limit: self.limit })
  }
}

pub struct TextLines<Reader> {
  input: Option<Reader>,
  line: Line,
}

#[must_use]
pub fn text_lines<Reader: BufRead>(
  input: Reader,
  limit: u32,
) -> Result<TextLines<Reader>, Never> {
  let Ok(line) = Line::new(limit, LineEnding::OptionalAtEof);
  Ok(TextLines {
    input: Some(input),
    line,
  })
}

impl<Reader: BufRead> Iterator for TextLines<Reader> {
  type Item = io::Result<String>;

  fn next(&mut self) -> Option<Self::Item> {
    let input = self.input.as_mut()?;
    let Ok(()) = self.line.clear();

    match self.line.read_line(input) {
      Ok(Some(bytes)) => {
        let Ok(line) = Self::next_line(bytes);
        Some(
          std::str::from_utf8(line)
            .map(str::to_owned)
            .map_err(|fault| io::Error::new(io::ErrorKind::InvalidData, fault)),
        )
      }
      Ok(None) => {
        self.input = None;
        None
      }
      Err(fault) => {
        self.input = None;
        Some(Err(io::Error::from(fault)))
      }
    }
  }
}

impl<Reader: BufRead> TextLines<Reader> {
  fn next_line(bytes: &[u8]) -> core::result::Result<&[u8], Never> {
    Ok(match bytes.strip_suffix(b"\r") {
      Some(content) => content,
      None => bytes,
    })
  }
}

enum InputLength {
  WithinLimit,
  TooLong,
}

impl From<bool> for InputLength {
  fn from(fits: bool) -> Self {
    match fits {
      true => Self::WithinLimit,
      false => Self::TooLong,
    }
  }
}

#[derive(Debug)]
pub enum ReadError {
  Io(io::Error),
  TooLong { limit: u32 },
  NotUtf8(FromUtf8Error),
}

impl std::fmt::Display for ReadError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Io(fault) => write!(to, "{fault}"),
      Self::TooLong { limit } => write!(to, "the input exceeds its {limit}-byte limit"),
      Self::NotUtf8(fault) => write!(to, "the input is not UTF-8: {fault}"),
    }
  }
}

impl std::error::Error for ReadError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Io(fault) => Some(fault),
      Self::TooLong { .. } => None,
      Self::NotUtf8(fault) => Some(fault),
    }
  }
}

impl From<ReadError> for io::Error {
  fn from(fault: ReadError) -> io::Error {
    match fault {
      ReadError::Io(cause) => cause,
      ReadError::TooLong { .. } | ReadError::NotUtf8(_) => {
        io::Error::new(io::ErrorKind::InvalidData, fault)
      }
    }
  }
}

pub fn run<Reader: Read, Value, Failure>(
  mut reader: Reader,
  effect: impl Effect<Value, Failure, Reader>,
) -> Result<Value, Failure> {
  effect.run(&mut reader)
}

#[must_use = "this effect does nothing until it is run"]
pub fn bytes<Reader: Read + ?Sized>(limit: u32) -> impl Effect<Vec<u8>, ReadError, Reader> {
  move |reader: &mut Reader| {
    let data = payload(limit).run(reader)?;
    let Ok(buffer) = data.into_vec();

    Ok(buffer)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn payload<Reader: Read + ?Sized>(limit: u32) -> impl Effect<Bytes, ReadError, Reader> {
  move |reader: &mut Reader| read_payload(reader, limit)
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  allow(
    explicit057_no_unbounded_wait,
    reason = "the caller owns the reader and its deadline; a generic Read has no timeout setting, and this function bounds only its byte count"
  )
)]
fn read_payload(reader: impl Read, limit: u32) -> Result<Bytes, ReadError> {
  let budget = u64::from(limit).min(MAX_READ_BYTES);
  let Ok(allowed) = fitted::<_, u32>(budget);
  let probe = u64::from(limit)
    .checked_add(1)
    .ok_or(ReadError::TooLong { limit: allowed })?;
  let mut bounded = reader.take(probe.min(MAX_PROBE_BYTES));
  let mut buffer = Vec::new();

  bounded.read_to_end(&mut buffer).map_err(ReadError::Io)?;

  let Ok(length) = fixed_index(buffer.len());

  match InputLength::from(length <= budget) {
    InputLength::WithinLimit => Ok(Bytes::from(buffer)),
    InputLength::TooLong => Err(ReadError::TooLong { limit: allowed }),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn text<Reader: Read + ?Sized>(limit: u32) -> impl Effect<String, ReadError, Reader> {
  move |reader: &mut Reader| {
    let buffer = payload(limit).run(reader)?;

    buffer.into_utf8().map_err(ReadError::NotUtf8)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fragmented_frames_leave_the_next_line_in_the_reader() -> Result<(), ReadError> {
    let mut input = io::BufReader::with_capacity(2, b"abc\n\nnext\n".as_slice());
    let Ok(mut line) = Line::new(5, LineEnding::Required);

    let part = Effect::run(line.read_part(), &mut input)?;
    let Ok(fragment) = line.bytes();
    assert_eq!(part, LinePart::Partial);
    assert_eq!(fragment, b"ab");
    let first = Effect::run(line.read(), &mut input)?;
    assert_eq!(first, Some(b"abc".as_slice()));
    let Ok(()) = line.clear();
    let empty = Effect::run(line.read(), &mut input)?;
    assert_eq!(empty, Some(b"".as_slice()));
    let second = Effect::run(line.read(), &mut input)?;
    assert_eq!(second, Some(b"next".as_slice()));
    let Ok(()) = line.clear();
    let end = Effect::run(line.read(), &mut input)?;
    assert_eq!(end, None);

    Ok(())
  }

  #[test]
  fn oversized_and_truncated_frames_never_complete() -> Result<(), ReadError> {
    let Ok(mut line) = Line::new(4, LineEnding::Required);

    assert!(matches!(
      Effect::run(line.read(), &mut b"abcd\n".as_slice()),
      Err(ReadError::TooLong { limit: 4 })
    ));
    let Ok(buffered) = line.bytes();
    assert!(buffered.is_empty());
    assert!(matches!(
      Effect::run(line.read(), &mut b"abc".as_slice()),
      Err(ReadError::Io(fault)) if fault.kind() == io::ErrorKind::UnexpectedEof
    ));

    Ok(())
  }

  #[test]
  fn empty_short_and_exactly_fitting_inputs_are_complete() -> Result<(), ReadError> {
    let empty = run(b"".as_slice(), bytes(0))?;
    let short = run(b"ab".as_slice(), bytes(3))?;
    let exact = run(b"abc".as_slice(), bytes(3))?;

    assert!(empty.is_empty());
    assert_eq!(short, b"ab");
    assert_eq!(exact, b"abc");

    Ok(())
  }

  #[test]
  fn an_oversized_input_is_refused_after_one_extra_byte() {
    let mut input = b"abcdef".as_slice();

    assert!(matches!(
      run(&mut input, bytes(3)),
      Err(ReadError::TooLong { limit: 3 })
    ));
    assert_eq!(input, b"ef");
    assert!(matches!(
      run(b"x".as_slice(), bytes(0)),
      Err(ReadError::TooLong { limit: 0 })
    ));
  }

  #[test]
  fn a_source_that_never_ends_is_still_bounded() {
    assert!(matches!(
      run(io::repeat(b'x'), bytes(16)),
      Err(ReadError::TooLong { limit: 16 })
    ));
  }

  #[test]
  fn text_is_counted_in_bytes_and_invalid_text_is_refused() -> Result<(), ReadError> {
    let decoded = run("é".as_bytes(), text(2))?;

    assert_eq!(decoded, "é");
    assert!(matches!(
      run("é".as_bytes(), text(1)),
      Err(ReadError::TooLong { limit: 1 })
    ));
    assert!(matches!(
      run(b"\xff".as_slice(), text(1)),
      Err(ReadError::NotUtf8(_))
    ));

    Ok(())
  }

  struct Failing;

  impl Read for Failing {
    fn read(
      &mut self,
      _into: &mut [u8],
    ) -> io::Result<console_core_application_programming_interface_compatibility::NativeSize>
    {
      Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }
  }

  #[test]
  fn read_errors_keep_their_original_kind() {
    let fault = run(b"ab".as_slice().chain(Failing), bytes(3)).unwrap_err();
    let io_fault = io::Error::from(fault);

    assert_eq!(io_fault.kind(), io::ErrorKind::PermissionDenied);
  }

  #[test]
  fn oversized_input_is_invalid_data_at_an_io_boundary() {
    let fault = run(b"abcd".as_slice(), bytes(3)).unwrap_err();
    let io_fault = io::Error::from(fault);

    assert_eq!(io_fault.kind(), io::ErrorKind::InvalidData);
    assert!(
      io_fault
        .get_ref()
        .is_some_and(|cause| cause.is::<ReadError>())
    );
  }
}
