//! Error types for JPEG 2000 decoding.

use core::fmt;

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DecodeError {
    Format(e: FormatError) => "{e}",
    Marker(e: MarkerError) => "{e}",
    Tile(e: TileError) => "{e}",
    Validation(e: ValidationError) => "{e}",
    Decoding(e: DecodingError) => "{e}",
    Color(e: ColorError) => "{e}",
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
  InvalidSignature,

  InvalidFileType,

  InvalidBox,

  MissingCodestream,

  Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerError {
  Invalid,

  Unsupported,

  Expected(&'static str),

  Absent(&'static str),

  ParseFailure(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileError {
  Invalid,

  InvalidIndex,

  InvalidOffsets,

  PpmPptConflict,
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ValidationError {
    InvalidDimensions => "invalid image dimensions",
    ImageTooLarge => "image is too large",
    TooManyChannels => "image has too many channels",
    InvalidComponentMetadata => "invalid component metadata",
    InvalidProgressionOrder => "invalid progression order",
    InvalidTransformation => "invalid transformation type",
    InvalidQuantizationStyle => "invalid quantization style",
    MissingPrecinctExponents => "missing exponents for precinct sizes",
    InsufficientExponents => "not enough exponents provided in header",
    MissingStepSize => "missing exponent step size",
    InvalidExponents => "invalid quantization exponents",
  }
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DecodingError {
    CodeBlockDecodeFailure => "failed to decode code-block",
    TooManyBitplanes => "number of bitplanes is too large",
    TooManyCodingPasses => "code-block contains too many coding passes",
    InvalidBitplaneCount => "invalid number of bitplanes",
    InvalidPrecinct => "a precinct was invalid",
    InvalidProgressionIterator => "a progression iterator was invalid",
    UnexpectedEof => "unexpected end of data",
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorError {
  Mct,

  PaletteResolutionFailed,

  SyccConversionFailed,

  LabConversionFailed,
}

impl fmt::Display for FormatError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidSignature => write!(f, "invalid JP2 signature"),
      Self::InvalidFileType => write!(f, "invalid JP2 file type"),
      Self::InvalidBox => write!(f, "invalid JP2 box"),
      Self::MissingCodestream => write!(f, "missing codestream data"),
      Self::Unsupported => write!(f, "unsupported JP2 image"),
    }
  }
}

impl fmt::Display for MarkerError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Invalid => write!(f, "invalid marker"),
      Self::Unsupported => write!(f, "unsupported marker"),
      Self::Expected(marker) => write!(f, "expected {marker} marker"),
      Self::Absent(marker) => write!(f, "missing {marker} marker"),
      Self::ParseFailure(marker) => write!(f, "failed to parse {marker} marker"),
    }
  }
}

impl fmt::Display for TileError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Invalid => write!(f, "image contains no tiles"),
      Self::InvalidIndex => write!(f, "invalid tile index in tile-part header"),
      Self::InvalidOffsets => write!(f, "invalid tile offsets"),
      Self::PpmPptConflict => {
        write!(
          f,
          "PPT marker present when PPM marker exists in main header"
        )
      }
    }
  }
}

impl fmt::Display for ColorError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Mct => write!(f, "multi-component transform failed"),
      Self::PaletteResolutionFailed => write!(f, "failed to resolve palette indices"),
      Self::SyccConversionFailed => write!(f, "failed to convert from sYCC to RGB"),
      Self::LabConversionFailed => write!(f, "failed to convert from LAB to RGB"),
    }
  }
}

impl core::error::Error for DecodeError {}

impl core::error::Error for FormatError {}

impl core::error::Error for MarkerError {}

impl core::error::Error for TileError {}

impl core::error::Error for ValidationError {}

impl core::error::Error for DecodingError {}

impl core::error::Error for ColorError {}

impl From<FormatError> for DecodeError {
  fn from(e: FormatError) -> Self {
    Self::Format(e)
  }
}

impl From<MarkerError> for DecodeError {
  fn from(e: MarkerError) -> Self {
    Self::Marker(e)
  }
}

impl From<TileError> for DecodeError {
  fn from(e: TileError) -> Self {
    Self::Tile(e)
  }
}

impl From<ValidationError> for DecodeError {
  fn from(e: ValidationError) -> Self {
    Self::Validation(e)
  }
}

impl From<DecodingError> for DecodeError {
  fn from(e: DecodingError) -> Self {
    Self::Decoding(e)
  }
}

impl From<ColorError> for DecodeError {
  fn from(e: ColorError) -> Self {
    Self::Color(e)
  }
}

pub type Result<T> = core::result::Result<T, DecodeError>;
