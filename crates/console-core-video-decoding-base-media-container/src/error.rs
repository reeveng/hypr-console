//! The ways a film's boxes can fail to be read.
//!
//! A part that ends before what it says it holds is `Truncated`, named by the
//! part, and a box whose framing is wrong is `Framing`, which is what the shared
//! box reader said about it. `Invalid` is a box that is all there and says
//! something the format does not allow, each case named for what it said, and
//! `TooLarge` is a count past the ceiling this reader sets before it allocates.
//! A track or a sample asked for by a position the file does not have is its
//! own case, so a caller can tell a short file from a wrong question.

use core::fmt;

use console_core_byte_sources::SourceError;

use console_core_base_media_boxes::BoxError;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Error {
    Io(fault: SourceError) => "I/O error: {fault}",
    Truncated(part: &'static str) => "truncated data while reading {part}",
    Framing(fault: BoxError) => "invalid data: {fault}",
    Invalid(said: Invalid) => "invalid data: {said}",
    Unsupported(what: Unsupported) => "unsupported: {what}",
    TooLarge(what: &'static str) => "size limit exceeded: {what}",
    NoMoov => "no moov box found",
    NoSuchSample(sample: u32) => "sample index {sample} out of range",
  }
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Invalid {
    TrackWithoutMedia => "trak without mdia",
    ChunksOutOfOrder => "stsc first_chunk values are not increasing from 1",
    CompactSizeField(field: u32) => "stz2 field size {field}",
    FragmentWithoutHeader => "traf without tfhd",
    Av1MarkerMissing => "av1C marker bit not set",
    ApvRecordVersion(version: u8) =>
      "unsupported APVDecoderConfigurationRecord version {version}",
    ApvBoxVersion(version: u8) => "unsupported apvC FullBox version {version}",
    EsdsTag(tag: u8) => "esds: expected ES_Descriptor, got tag {tag}",
    EsdsWithoutDecoderConfig => "esds without DecoderConfigDescriptor",
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
  CompressedMovieHeader,
}

impl fmt::Display for Unsupported {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Unsupported::CompressedMovieHeader => write!(to, "compressed movie header (cmov)"),
    }
  }
}

impl core::error::Error for Error {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      Error::Io(fault) => Some(fault),
      Error::Framing(fault) => Some(fault),
      Error::Truncated(_)
      | Error::Invalid(_)
      | Error::Unsupported(_)
      | Error::TooLarge(_)
      | Error::NoMoov
      | Error::NoSuchSample(_) => None,
    }
  }
}

impl From<SourceError> for Error {
  fn from(fault: SourceError) -> Self {
    Error::Io(fault)
  }
}

impl From<BoxError> for Error {
  fn from(fault: BoxError) -> Self {
    match fault {
      BoxError::Truncated { .. } => Error::Truncated("box header"),
      BoxError::InvalidSize { .. } | BoxError::ExceedsContainer { .. } => Error::Framing(fault),
    }
  }
}

impl From<Invalid> for Error {
  fn from(said: Invalid) -> Self {
    Error::Invalid(said)
  }
}
