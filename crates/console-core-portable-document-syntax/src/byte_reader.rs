//! A byte reader.

use console_core_computer_concepts::Equality;
use console_core_never::Never;
use core::ops::Range;

pub(crate) enum Advance {
  Complete,
  Incomplete,
}

impl<T> From<Option<T>> for Advance {
  fn from(read: Option<T>) -> Self {
    read.map_or(Self::Incomplete, |_| Self::Complete)
  }
}

impl Advance {
  fn optional(self) -> Result<Option<()>, Never> {
    Ok(match self {
      Self::Complete => Some(()),
      Self::Incomplete => None,
    })
  }
}

enum ByteMatch {
  Matches,
  Differs,
}

impl From<bool> for ByteMatch {
  fn from(matches: bool) -> Self {
    match matches {
      true => Self::Matches,
      false => Self::Differs,
    }
  }
}

#[derive(Clone, Debug)]
pub struct Reader<'a> {
  pub data: &'a [u8],

  pub offset: u64,
}

impl<'a> Reader<'a> {
  #[inline]
  pub fn new(data: &'a [u8]) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { data, offset: 0 })
  }

  #[inline]
  pub fn new_with(
    data: &'a [u8],
    offset: u64,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { data, offset })
  }

  #[inline]
  pub fn at_end(&self) -> core::result::Result<crate::End, console_core_never::Never> {
    let Ok(length) = console_core_number_conversion::fixed_index(self.data.len());
    Ok(match self.offset.cmp(&length) {
      core::cmp::Ordering::Less => crate::End::Pending,
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => crate::End::Reached,
    })
  }

  #[inline]
  pub fn jump_to_end(&mut self) -> core::result::Result<(), console_core_never::Never> {
    let Ok(length) = self.len();
    self.offset = length;

    Ok(())
  }

  #[inline]
  pub fn jump(&mut self, offset: u64) -> core::result::Result<(), console_core_never::Never> {
    self.offset = offset;

    Ok(())
  }

  #[inline]
  pub fn tail(&mut self) -> core::result::Result<Option<&'a [u8]>, console_core_never::Never> {
    let Ok(start) = console_core_number_conversion::index(self.offset);
    Ok(self.data.get(start..))
  }

  #[inline]
  #[allow(
    clippy::len_without_is_empty,
    reason = "is_empty answers an Emptiness, which is not the bool clippy looks for"
  )]
  pub fn len(&self) -> core::result::Result<u64, console_core_never::Never> {
    console_core_number_conversion::fixed_index(self.data.len())
  }

  #[inline]
  pub fn is_empty(&self) -> core::result::Result<crate::Emptiness, console_core_never::Never> {
    Ok(match self.data.len() {
      0 => crate::Emptiness::Empty,
      1.. => crate::Emptiness::NonEmpty,
    })
  }

  #[inline]
  pub fn range(
    &self,
    range: Range<u64>,
  ) -> core::result::Result<Option<&'a [u8]>, console_core_never::Never> {
    let Ok(bounds) = console_core_number_conversion::indices(range);
    Ok(self.data.get(bounds))
  }

  #[inline]
  pub fn offset(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.offset)
  }

  #[inline]
  pub fn read_bytes(
    &mut self,
    len: u64,
  ) -> core::result::Result<Option<&'a [u8]>, console_core_never::Never> {
    let Ok(explicit_value) = self.peek_bytes(len);
    let v = match explicit_value {
      Some(value) => value,
      None => return Ok(None),
    };

    self.offset = self.offset.wrapping_add(len);

    Ok(Some(v))
  }

  #[inline]
  pub fn read_byte(&mut self) -> core::result::Result<Option<u8>, console_core_never::Never> {
    let Ok(explicit_value) = self.peek_byte();
    let v = match explicit_value {
      Some(value) => value,
      None => return Ok(None),
    };

    let Ok(()) = self.forward();

    Ok(Some(v))
  }

  #[inline]
  pub fn skip_bytes(
    &mut self,
    len: u64,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(advanced) = self.advance_bytes(len);

    advanced.optional()
  }

  pub(crate) fn advance_bytes(&mut self, len: u64) -> Result<Advance, Never> {
    let Ok(bytes) = self.read_bytes(len);

    Ok(Advance::from(bytes))
  }

  #[inline]
  pub fn peek_bytes(
    &self,
    len: u64,
  ) -> core::result::Result<Option<&'a [u8]>, console_core_never::Never> {
    match self.offset.checked_add(len) {
      Some(end) => self.range(self.offset..end),
      None => Ok(None),
    }
  }

  #[inline]
  pub fn peek_byte(&self) -> core::result::Result<Option<u8>, console_core_never::Never> {
    let Ok(position) = console_core_number_conversion::index(self.offset);
    Ok(self.data.get(position).copied())
  }

  #[inline]
  pub fn eat(
    &mut self,
    f: impl Fn(u8) -> bool,
  ) -> core::result::Result<Option<u8>, console_core_never::Never> {
    let Ok(explicit_value) = self.peek_byte();
    let val = match explicit_value {
      Some(value) => value,
      None => return Ok(None),
    };

    Ok(match ByteMatch::from(f(val)) {
      ByteMatch::Matches => {
        let Ok(()) = self.forward();
        Some(val)
      }
      ByteMatch::Differs => None,
    })
  }

  #[inline]
  pub fn forward(&mut self) -> core::result::Result<(), console_core_never::Never> {
    self.offset = self.offset.wrapping_add(1);

    Ok(())
  }

  #[inline]
  pub fn forward_if(
    &mut self,
    f: impl Fn(u8) -> bool,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(eaten) = self.eat(f);

    Advance::from(eaten).optional()
  }

  #[inline]
  pub fn forward_while_1(
    &mut self,
    f: impl Fn(u8) -> bool,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(eaten) = self.eat(&f);

    match Advance::from(eaten) {
      Advance::Complete => {}
      Advance::Incomplete => return Ok(None),
    }

    let Ok(()) = self.forward_while(f);

    Ok(Some(()))
  }

  #[inline]
  pub fn forward_tag(
    &mut self,
    tag: &[u8],
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(advanced) = self.advance_tag(tag);

    advanced.optional()
  }

  pub(crate) fn advance_tag(&mut self, tag: &[u8]) -> Result<Advance, Never> {
    let Ok(peeked) = self.peek_tag(tag);

    match ByteMatch::from(peeked.is_some()) {
      ByteMatch::Matches => {}
      ByteMatch::Differs => return Ok(Advance::Incomplete),
    }

    let Ok(length) = console_core_number_conversion::fixed_index(tag.len());
    self.offset = self.offset.wrapping_add(length);

    Ok(Advance::Complete)
  }

  #[inline]
  pub fn forward_while(
    &mut self,
    f: impl Fn(u8) -> bool,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(tail) = self.tail();
    let segment = match tail {
      Some(bytes) => bytes,
      None => return Ok(()),
    };

    for &byte in segment {
      match ByteMatch::from(f(byte)) {
        ByteMatch::Matches => {
          let Ok(()) = self.forward();
        }
        ByteMatch::Differs => break,
      }
    }

    Ok(())
  }

  #[inline]
  pub fn peek_tag(
    &self,
    tag: &[u8],
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let mut cloned = self.clone();

    for b in tag.iter().copied() {
      let Ok(peek_byte) = cloned.peek_byte();

      match Equality::from(peek_byte == Some(b)) {
        Equality::Equal => {
          let Ok(()) = cloned.forward();
        }
        Equality::Unequal => {
          return Ok(None);
        }
      }
    }

    Ok(Some(()))
  }

  #[inline]
  pub fn read_u16(&mut self) -> core::result::Result<Option<u16>, console_core_never::Never> {
    let Ok(read) = self.read_bytes(2);

    Ok(match read {
      Some([b0, b1]) => Some(u16::from_be_bytes([*b0, *b1])),
      Some(_) | None => None,
    })
  }

  #[inline]
  pub fn read_u32(&mut self) -> core::result::Result<Option<u32>, console_core_never::Never> {
    let Ok(read) = self.read_bytes(4);

    Ok(match read {
      Some([b0, b1, b2, b3]) => Some(u32::from_be_bytes([*b0, *b1, *b2, *b3])),
      Some(_) | None => None,
    })
  }

  #[inline]
  pub fn read_u64(&mut self) -> core::result::Result<Option<u64>, console_core_never::Never> {
    let Ok(read) = self.read_bytes(8);

    Ok(match read {
      Some([b0, b1, b2, b3, b4, b5, b6, b7]) => {
        Some(u64::from_be_bytes([*b0, *b1, *b2, *b3, *b4, *b5, *b6, *b7]))
      }
      Some(_) | None => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::Reader;

  #[test]
  fn peek_bytes_rejects_overflowing_len() {
    let Ok(mut reader) = Reader::new_with(b"abc", 1);
    assert_eq!(reader.read_bytes(u64::MAX), Ok(None));
    assert_eq!(reader.offset(), Ok(1));
    assert_eq!(reader.peek_bytes(2), Ok(Some(&b"bc"[..])));
  }
}
