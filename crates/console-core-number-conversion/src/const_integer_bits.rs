//! Resize a little-endian integer representation during constant evaluation.
//!
//! Widening sign-extends signed integers and zero-extends unsigned integers.
//! Narrowing retains the low bytes for either kind of integer.
//! The byte and word conversions used in const table loops avoid slice copies.

use console_core_never::Never;

#[doc = "Convert integers in const expressions while retaining their low destination bits."]
#[macro_export]
macro_rules! const_wrapped_integer {
    (unsigned ::core::primitive::u8 => ::core::primitive::u16, $value:expr) => {
        ::core::primitive::u16::from_le_bytes([$value, 0])
    };
    (unsigned ::core::primitive::u16 => ::core::primitive::u8, $value:expr) => {
        match ::core::primitive::u16::to_le_bytes($value) {
            [low_byte, _] => low_byte,
        }
    };
    (unsigned $source:ty => $destination:ty, $value:expr) => {
        $crate::const_wrapped_integer!(@ resize_unsigned_le_bytes, $source, $destination, $value)
    };
    (signed $source:ty => $destination:ty, $value:expr) => {
        $crate::const_wrapped_integer!(@ resize_signed_le_bytes, $source, $destination, $value)
    };
    (@ $resize:ident, $source:ty, $destination:ty, $value:expr) => {
        <$destination>::from_le_bytes(
            match $crate::$resize(<$source>::to_le_bytes($value)) {
                ::core::result::Result::Ok(resized_bytes) => resized_bytes,
            },
        )
    };
}

#[inline]
#[doc(hidden)]
pub const fn resize_unsigned_le_bytes<const FROM: usize, const TO: usize>(
  bytes: [u8; FROM],
) -> Result<[u8; TO], Never> {
  resize_le_bytes(bytes, 0)
}

#[inline]
#[doc(hidden)]
pub const fn resize_signed_le_bytes<const FROM: usize, const TO: usize>(
  bytes: [u8; FROM],
) -> Result<[u8; TO], Never> {
  let padding = match bytes.last() {
    Some(128..=u8::MAX) => u8::MAX,
    Some(0..=127) | None => 0,
  };

  resize_le_bytes(bytes, padding)
}

#[inline]
const fn resize_le_bytes<const FROM: usize, const TO: usize>(
  source: [u8; FROM],
  padding: u8,
) -> Result<[u8; TO], Never> {
  let mut destination = [padding; TO];

  match destination.first_chunk_mut::<FROM>() {
    Some(low_bytes) => *low_bytes = source,
    None => match source.first_chunk::<TO>() {
      Some(low_bytes) => destination = *low_bytes,
      None => {}
    },
  }

  Ok(destination)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn constant_resizing_keeps_low_bytes_and_extends_the_source_sign() {
    const NEGATIVE: Result<[u8; 3], Never> = resize_signed_le_bytes([0x12, 0x80]);
    const POSITIVE: Result<[u8; 3], Never> = resize_signed_le_bytes([0x80, 0x7f]);
    const UNSIGNED: Result<[u8; 3], Never> = resize_unsigned_le_bytes([0x12, 0x80]);

    assert_eq!(NEGATIVE, Ok([0x12, 0x80, 0xff]));
    assert_eq!(POSITIVE, Ok([0x80, 0x7f, 0]));
    assert_eq!(UNSIGNED, Ok([0x12, 0x80, 0]));
    assert_eq!(resize_signed_le_bytes([0x12, 0x80]), Ok([0x12]));
    assert_eq!(resize_unsigned_le_bytes([1, 2]), Ok([1, 2]));
    assert_eq!(resize_signed_le_bytes([]), Ok([0, 0]));
    assert_eq!(resize_unsigned_le_bytes([1]), Ok([]));
  }
}
