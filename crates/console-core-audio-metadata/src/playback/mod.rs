//! Readers for the tags an audio file carries: ID3v2, the genre numbers ID3v1
//! left behind, FLAC and Vorbis comments, RIFF INFO chunks and the names
//! iTunes gives free-form atoms. Each takes bytes already cut out of its
//! container and hands back tags and pictures, so the containers decide where
//! a block is and none of them reads a tag format twice.
//! Text tags replace each malformed UTF-8 sequence with U+FFFD so a damaged
//! tag can still display its valid text.
//!
//! These readers come from Symphonia's metadata crate, by the Project
//! Symphonia developers under MPL-2.0.

use console_core_audio_decoding_interfaces::errors::Error;
use console_core_byte_streams::ReadBytes;
use console_core_never::Never;
use std::borrow::Cow;

use crate::xiph::Fields;

pub mod flac;
pub mod id3v1;
pub mod id3v2;
pub mod itunes;
pub mod riff;
pub mod vorbis;

fn utf8_with_replacement(bytes: &[u8]) -> Result<Cow<'_, str>, Never> {
  let (text, _had_malformed_sequences) = encoding_rs::UTF_8.decode_without_bom_handling(bytes);

  Ok(text)
}

struct Stream<'a, B>(&'a mut B);

impl<B: ReadBytes> Fields for Stream<'_, B> {
  type Bytes = Box<[u8]>;
  type Error = Error;

  fn little_endian(&mut self) -> Result<u32, Error> {
    self.0.read_u32().map_err(Error::from)
  }

  fn big_endian(&mut self) -> Result<u32, Error> {
    self.0.read_be_u32().map_err(Error::from)
  }

  fn skip(&mut self, count: u64) -> Result<(), Error> {
    self.0.ignore_bytes(count).map_err(Error::from)
  }

  fn bytes(&mut self, count: u64) -> Result<Box<[u8]>, Error> {
    self.0.read_boxed_slice_exact(count).map_err(Error::from)
  }

  fn description(&mut self, count: u64) -> Result<Box<[u8]>, Error> {
    self.bytes(count)
  }
}
