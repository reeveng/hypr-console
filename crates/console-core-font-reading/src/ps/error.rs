//! Errors that may occur when processing PostScript fonts.

use crate::ReadError;

console_core_failures::failure! {
  #[derive(Clone, Debug)]
  pub enum Error {
    InvalidFontFormat => "invalid font format",
    InvalidIndexOffsetSize(size: u8) =>
      "invalid offset size of {size} for INDEX (expected 1-4)",
    ZeroOffsetInIndex => "invalid offset of 0 in INDEX (must be >= 1)",
    InvalidVariationStoreIndex(index: u16) =>
      "variation store index {index} referenced an invalid variation region",
    StackOverflow => "attempted to push a value to a full stack",
    StackUnderflow => "attempted to pop a value from an empty stack",
    InvalidStackAccess(index: u64) => "invalid stack access for index {index}",
    ExpectedI32StackEntry(index: u64) =>
      "attempted to read an integer at stack index {index}, but found a fixed point value",
    InvalidNumber => "number is in an invalid format",
    InvalidDictOperator(operator: u8) => "dictionary operator {operator} is invalid",
    InvalidCharstringOperator(operator: u8) => "charstring operator {operator} is invalid",
    CharstringNestingDepthLimitExceeded =>
      ("exceeded subroutine nesting depth limit {} while evaluating a charstring", crate::ps::cs::NESTING_DEPTH_LIMIT),
    MissingSubroutines =>
      "encountered a callsubr operator but no subroutine index was provided",
    MissingBlendState => "encountered a blend operator but no blend state was provided",
    MissingFdArray => "CFF table does not contain a font dictionary index",
    MissingPrivateDict => "CFF table does not contain a private dictionary",
    MissingCharstrings => "CFF table does not contain a charstrings index",
    MissingCharset => "CFF table does not contain a valid charset",
    InvalidSeacCode(code: i32) => "seac code {code} is not valid",
    Read(err: ReadError) => "{err}",
  }
}

impl From<ReadError> for Error {
  fn from(value: ReadError) -> Self {
    Self::Read(value)
  }
}

impl core::error::Error for Error {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      Self::Read(err) => Some(err),
      Self::InvalidFontFormat
      | Self::InvalidIndexOffsetSize(_)
      | Self::ZeroOffsetInIndex
      | Self::InvalidVariationStoreIndex(_)
      | Self::StackOverflow
      | Self::StackUnderflow
      | Self::InvalidStackAccess(_)
      | Self::ExpectedI32StackEntry(_)
      | Self::InvalidNumber
      | Self::InvalidDictOperator(_)
      | Self::InvalidCharstringOperator(_)
      | Self::CharstringNestingDepthLimitExceeded
      | Self::MissingSubroutines
      | Self::MissingBlendState
      | Self::MissingFdArray
      | Self::MissingPrivateDict
      | Self::MissingCharstrings
      | Self::MissingCharset
      | Self::InvalidSeacCode(_) => None,
    }
  }
}
