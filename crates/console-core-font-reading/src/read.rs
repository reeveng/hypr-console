//! The requirements a font record supplies to its byte reader.

use console_core_font_types::{FixedSize, Scalar, Tag};

use crate::font_data::FontData;

pub trait FontRead<'a>: Sized {
  fn read(data: FontData<'a>) -> Result<Self, ReadError>;
}

pub trait ReadArgs {
  type Arguments: Copy;
}

pub trait FontReadWithArgs<'a>: Sized + ReadArgs {
  fn read_with_args(data: FontData<'a>, args: &Self::Arguments) -> Result<Self, ReadError>;
}

impl<'a, T: FontRead<'a>> ReadArgs for T {
  type Arguments = ();
}

impl<'a, T: FontRead<'a>> FontReadWithArgs<'a> for T {
  fn read_with_args(data: FontData<'a>, _args: &Self::Arguments) -> Result<Self, ReadError> {
    Self::read(data)
  }
}

pub trait Format<T> {
  const FORMAT: T;
}

pub trait Discriminant {
  fn read_discriminant(data: FontData<'_>) -> Result<u16, ReadError>;
}

pub trait ComputeSize: ReadArgs {
  fn compute_size(args: &Self::Arguments) -> Result<u64, ReadError>;
}

pub trait VarSize {
  type Size: Scalar + Into<u32>;

  fn read_len_at(data: FontData<'_>, position: u64) -> Result<u64, ReadError> {
    let size = data.read_at::<Self::Size>(position)?;
    let payload = u64::from(Into::<u32>::into(size));

    payload
      .checked_add(Self::Size::RAW_BYTE_LEN)
      .ok_or(ReadError::OutOfBounds)
  }

  fn total_len_for_count(data: FontData<'_>, count: u64) -> Result<u64, ReadError> {
    let mut position = 0u64;

    for _record in 0..count {
      let length = Self::read_len_at(data, position)?;

      match length {
        0 => return Ok(position),
        _nonzero => {
          let end = position.checked_add(length).ok_or(ReadError::OutOfBounds)?;

          position = end;
        }
      }
    }

    Ok(position)
  }
}

console_core_failures::failure! {
  #[derive(Debug, Clone, PartialEq)]
  pub enum ReadError {
    OutOfBounds => "An offset was out of bounds",
    InvalidFormat(format: i64) => "Invalid format '{format}'",
    InvalidSfnt(version: u32) => "Invalid sfnt version 0x{version:08X}",
    InvalidTtc(tag: Tag) => "Invalid ttc tag {tag}",
    InvalidCollectionIndex(index: u32) => "Invalid index {index} for font collection",
    InvalidArrayLen => "Specified array length not a multiple of item size",
    InvalidArrayIndex(position: u64) => "array index {position} is out of bounds",
    ValidationError => "A validation error occurred",
    NullOffset => "An offset was unexpectedly null",
    TableIsMissing(tag: Tag) => "the {tag} table is missing",
    MetricIsMissing(tag: Tag) => "the {tag} metric is missing",
    MalformedData(message: &'static str) => "Malformed data: '{message}'",
  }
}

impl core::error::Error for ReadError {}

#[cfg(test)]
mod tests {
  use super::*;

  struct LengthField;

  impl VarSize for LengthField {
    type Size = u16;

    fn read_len_at(data: FontData<'_>, position: u64) -> Result<u64, ReadError> {
      data.read_at::<u16>(position).map(u64::from)
    }
  }

  #[test]
  fn a_zero_length_record_ends_the_extent_walk() {
    let Ok(data) = FontData::new(&[0, 2, 0, 4, 0, 1, 0, 0, 0, 20]);

    assert_eq!(LengthField::total_len_for_count(data, u64::MAX), Ok(6));
  }
}
