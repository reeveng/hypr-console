//! Paths carried through effects retain the host's filename bytes.

use alloc::string::String;
use alloc::vec::Vec;

use console_core_never::Never;
use console_core_state_machine::{Decoder, Encoder, ParseError, Serializable};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FilePath(Vec<u8>);

impl From<Vec<u8>> for FilePath {
  fn from(bytes: Vec<u8>) -> Self {
    Self(bytes)
  }
}

impl From<&str> for FilePath {
  fn from(text: &str) -> Self {
    Self(text.as_bytes().to_vec())
  }
}

impl From<String> for FilePath {
  fn from(text: String) -> Self {
    Self(text.into_bytes())
  }
}

impl AsRef<[u8]> for FilePath {
  fn as_ref(&self) -> &[u8] {
    &self.0
  }
}

impl Serializable for FilePath {
  fn encode(&self, encoder: &mut Encoder) -> Result<(), Never> {
    encoder.counted(&self.0)
  }

  fn decode(decoder: &mut Decoder<'_>) -> Result<Self, ParseError> {
    let path = decoder.counted_slice()?;

    Ok(Self(path.to_vec()))
  }
}
