use console_core_arithmetic::WithinLimitsAdd;
use console_core_bytes::Cursor;
use console_core_never::Never;

use crate::ParseError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remaining {
  Present,
  Absent,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a>(Cursor<'a>);

impl<'a> Reader<'a> {
  pub(crate) fn new(data: &'a [u8]) -> Result<Self, Never> {
    let Ok(cursor) = Cursor::new(data);

    Ok(Self(cursor))
  }

  pub(crate) fn remaining(&self) -> Result<Remaining, Never> {
    let Ok(rest) = self.0.rest();

    Ok(match rest {
      [] => Remaining::Absent,
      [_first, ..] => Remaining::Present,
    })
  }

  pub(crate) fn u8(&mut self) -> Result<u8, ParseError> {
    self.0.byte().map_err(|_| ParseError::Truncated)
  }

  pub(crate) fn u16(&mut self) -> Result<u16, ParseError> {
    self.0.u16_be().map_err(|_| ParseError::Truncated)
  }

  pub(crate) fn u32(&mut self) -> Result<u32, ParseError> {
    self.0.u32_be().map_err(|_| ParseError::Truncated)
  }

  pub(crate) fn n_bytes(&mut self, width: u8) -> Result<u32, ParseError> {
    match width {
      1 => self.u8().map(u32::from),
      2 => self.u16().map(u32::from),
      3 => self.0.u24_be().map_err(|_| ParseError::Truncated),
      4 => self.u32(),
      _other_width => Err(ParseError::BadSegment),
    }
  }

  pub(crate) fn take(&mut self, length: u32) -> Result<&'a [u8], ParseError> {
    self
      .0
      .take(u64::from(length))
      .map_err(|_| ParseError::Truncated)
  }

  pub(crate) fn terminated(&mut self) -> Result<&'a [u8], ParseError> {
    self.0.take_until(0).map_err(|_| ParseError::Truncated)
  }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Bits<'a> {
  rest: &'a [u8],
  used: u8,
}

impl<'a> Bits<'a> {
  pub(crate) fn new(data: &'a [u8]) -> Result<Bits<'a>, Never> {
    Ok(Bits {
      rest: data,
      used: 0,
    })
  }

  pub(crate) fn bit(&mut self) -> Result<u32, ParseError> {
    match self.rest {
      [] => Err(ParseError::Truncated),
      [byte, after @ ..] => {
        let bit = byte.rotate_left(u32::from(self.used).within_limits_add(1)) & 1;

        match self.used {
          7 => {
            self.rest = after;
            self.used = 0;
          }
          _within_the_byte => self.used = self.used.within_limits_add(1),
        }

        Ok(u32::from(bit))
      }
    }
  }
}
