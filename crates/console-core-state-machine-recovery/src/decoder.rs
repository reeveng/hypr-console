//! Borrow counted fields from a recovery record without allocating.

use console_core_bytes::Cursor;
use console_core_never::Never;
use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version(pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
  Truncated,
  NotASnapshot,
  Corrupt,
  Trailing,
  UnknownTag(u8),
  NotText,
  Version(Version),
}

impl fmt::Display for ParseError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      ParseError::Truncated
      | ParseError::NotASnapshot
      | ParseError::Corrupt
      | ParseError::Trailing
      | ParseError::NotText => plain(self, to),
      ParseError::UnknownTag(_) | ParseError::Version(_) => named(self, to),
    }
  }
}

fn plain(error: &ParseError, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  match error {
    ParseError::Truncated => to.write_str("the snapshot ends before the state does"),
    ParseError::NotASnapshot => to.write_str("this is not a snapshot of a machine"),
    ParseError::Corrupt | ParseError::Trailing | ParseError::NotText => remainder(error, to),
    ParseError::UnknownTag(_) | ParseError::Version(_) => Ok(()),
  }
}

fn remainder(error: &ParseError, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  match error {
    ParseError::Corrupt => to.write_str("the snapshot's sum does not match what it holds"),
    ParseError::Trailing => to.write_str("the snapshot goes on after the state has ended"),
    ParseError::NotText => to.write_str("the snapshot holds text that is not UTF-8"),
    ParseError::Truncated
    | ParseError::NotASnapshot
    | ParseError::UnknownTag(_)
    | ParseError::Version(_) => Ok(()),
  }
}

fn named(error: &ParseError, to: &mut fmt::Formatter<'_>) -> fmt::Result {
  match error {
    ParseError::UnknownTag(tag) => write!(
      to,
      "the snapshot names a case, {tag}, that this layout does not have"
    ),
    ParseError::Version(Version(found)) => write!(
      to,
      "the snapshot was written by layout {found}, which nothing here reads"
    ),
    ParseError::Truncated
    | ParseError::NotASnapshot
    | ParseError::Corrupt
    | ParseError::Trailing
    | ParseError::NotText => Ok(()),
  }
}

impl core::error::Error for ParseError {}

#[derive(Debug)]
pub struct Decoder<'a> {
  pub(crate) cursor: Cursor<'a>,
}

impl<'a> Decoder<'a> {
  pub fn new(bytes: &'a [u8]) -> Result<Self, Never> {
    let Ok(cursor) = Cursor::new(bytes);

    Ok(Decoder { cursor })
  }

  pub fn byte(&mut self) -> Result<u8, ParseError> {
    self.cursor.byte().map_err(|_| ParseError::Truncated)
  }

  #[cfg(feature = "alloc")]
  pub fn bytes(&mut self) -> Result<console_core_bytes::Bytes, ParseError> {
    let bytes = self.counted_slice()?;
    let Ok(owned) = console_core_bytes::Bytes::copy_from_slice(bytes);

    Ok(owned)
  }

  pub fn counted_slice(&mut self) -> Result<&'a [u8], ParseError> {
    let count = self.cursor.u64_be().map_err(|_| ParseError::Truncated)?;

    let field = self.cursor.take(count);

    match field {
      Ok(bytes) => Ok(bytes),
      Err(_truncated) => {
        let Ok(_unread) = self.cursor.take_rest();

        Err(ParseError::Truncated)
      }
    }
  }

  pub fn finish(self) -> Result<(), ParseError> {
    let Ok(rest) = self.cursor.rest();

    match rest {
      [] => Ok(()),
      [_, ..] => Err(ParseError::Trailing),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn borrowed_fields_check_bounds_and_trailing_bytes() {
    let encoded = [0, 0, 0, 0, 0, 0, 0, 2, 4, 7, 9];
    let Ok(mut record) = Decoder::new(&encoded);
    let field = record.counted_slice();
    assert_eq!(field, Ok([4, 7].as_slice()));
    assert_eq!(record.finish(), Err(ParseError::Trailing));
    let exact = [0, 0, 0, 0, 0, 0, 0, 2, 4, 7];
    let Ok(mut complete) = Decoder::new(&exact);
    let read = complete.counted_slice();
    assert_eq!(read, field);
    assert_eq!(complete.finish(), Ok(()));

    let length = 2_u64.to_be_bytes();
    let Ok(mut short) = Decoder::new(&length);
    let missing = short.counted_slice();
    assert_eq!(missing, Err(ParseError::Truncated));
  }
}
