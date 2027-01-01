//! How a state is written down and read back, a field at a time.
//!
//! effect's `Schema` is a value that knows how to `encode` and `decode` a type;
//! here it is a trait on the type, because a Rust state is a type before it is
//! anything else, and a state made of other states writes itself by asking
//! each part to write itself. A number is written most significant byte first,
//! a length is a `u64` before what it counts, and a byte that stands for a case is a constant named
//! in the type that owns the case.
//!
//! Nothing here can be cut short or flipped without being met: `restore`
//! checks the sum over the whole snapshot before any `decode` is asked, so a
//! `ParseError` from a field is a snapshot written by a different layout, not
//! a bad disk. Length-prefixed binary fields can be borrowed during decoding.

use alloc::{string::String, vec::Vec};
use console_core_state_machine_contract::Fit;

use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::fitted;

use crate::{Decoder, ParseError, Version};

pub trait Serializable: Sized {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never>;

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError>;
}

#[doc = "An explicitly selected, versioned subset of program state."]
pub trait RecoveryRecord: Serializable + Eq {
  const APPLICATION: &'static str;
  const VERSION: u8;

  fn to_bytes(&self) -> Result<Vec<u8>, Never> {
    let Ok(mut encoder) = Encoder::new();
    let Ok(()) = encoder.byte(Self::VERSION);
    let Ok(()) = self.encode(&mut encoder);
    encoder.finish()
  }

  fn from_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
    let Ok(mut decoder) = Decoder::new(bytes);
    let version = decoder.byte()?;
    let Ok(fit) = Fit::between(&version, &Self::VERSION);
    let record = match fit {
      Fit::Same => Self::decode(&mut decoder)?,
      Fit::Different => {
        return Err(ParseError::Version(Version(version)));
      }
    };
    decoder.finish()?;
    Ok(record)
  }
}

impl<const N: usize> Serializable for [u8; N] {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(self)
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let mut bytes = [0; N];

    for byte in &mut bytes {
      let value = decoder.byte()?;
      *byte = value;
    }

    Ok(bytes)
  }
}

#[derive(Debug)]
pub struct Encoder {
  bytes: Vec<u8>,
}

impl Encoder {
  pub(crate) fn new() -> Result<Self, Never> {
    Ok(Encoder { bytes: Vec::new() })
  }

  pub fn byte(&mut self, byte: u8) -> Result<(), Never> {
    self.bytes.push(byte);

    Ok(())
  }

  pub fn bytes(&mut self, bytes: &[u8]) -> Result<(), Never> {
    self.bytes.extend_from_slice(bytes);

    Ok(())
  }

  pub fn counted(&mut self, bytes: &[u8]) -> Result<(), Never> {
    let Ok(count): Result<u64, Never> = fitted(bytes.len());
    let Ok(()) = count.encode(self);

    self.bytes(bytes)
  }

  pub(crate) fn finish(self) -> Result<Vec<u8>, Never> {
    Ok(self.bytes)
  }
}

impl Serializable for u8 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.byte(*self)
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.byte()
  }
}

impl Serializable for u16 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(&self.to_be_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.cursor.u16_be().map_err(|_| ParseError::Truncated)
  }
}

impl Serializable for u32 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(&self.to_be_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.cursor.u32_be().map_err(|_| ParseError::Truncated)
  }
}

impl Serializable for u64 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(&self.to_be_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.cursor.u64_be().map_err(|_| ParseError::Truncated)
  }
}

impl Serializable for i32 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(&self.to_be_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.cursor.i32_be().map_err(|_| ParseError::Truncated)
  }
}

impl Serializable for i64 {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.bytes(&self.to_be_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.cursor.i64_be().map_err(|_| ParseError::Truncated)
  }
}

impl Serializable for Bytes {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.counted(self)
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    decoder.bytes()
  }
}

impl Serializable for String {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.counted(self.as_bytes())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let bytes = decoder.bytes()?;

    bytes.into_utf8().map_err(|_not_text| ParseError::NotText)
  }
}

const NONE: u8 = 0;
const SOME: u8 = 1;

impl<T: Serializable> Serializable for Option<T> {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    match self {
      None => encoder.byte(NONE),
      Some(value) => {
        let Ok(()) = encoder.byte(SOME);

        value.encode(encoder)
      }
    }
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let tag = decoder.byte()?;

    match tag {
      NONE => Ok(None),
      SOME => T::decode(decoder).map(Some),
      unknown => Err(ParseError::UnknownTag(unknown)),
    }
  }
}

impl<T: Serializable> Serializable for Vec<T> {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    let Ok(count): Result<u64, Never> = fitted(self.len());
    let Ok(()) = count.encode(encoder);

    for item in self {
      let Ok(()) = item.encode(encoder);
    }

    Ok(())
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let count = u64::decode(decoder)?;
    let mut items = Vec::new();

    for _ in 0..count {
      let item = T::decode(decoder)?;

      items.push(item);
    }

    Ok(items)
  }
}

#[cfg(kani)]
#[path = "../proofs/schema.rs"]
mod proofs;
