use std::num::ParseFloatError;
use std::num::ParseIntError;
use std::str::ParseBoolError;

console_core_failures::failure! {
  #[derive(Debug)]
  pub enum Error {
    Xml(e: console_core_extensible_markup::Error) => e,
    NoFontconfig => "Can't find fontconfig element",
    InvalidFormat(msg: String) => ("Config format is invalid: {}", msg),
    IoError(e: std::io::Error) => ("IO error: {}", e),
    ParseEnumError(ty: &'static str, s: String) => ("Unknown variant for {}: {}", ty, s),
    ParseIntError(e: ParseIntError) => e,
    ParseFloatError(e: ParseFloatError) => e,
    ParseBoolError(e: ParseBoolError) => e,
  }
}

impl From<std::io::Error> for Error {
  fn from(e: std::io::Error) -> Self {
    Self::IoError(e)
  }
}

impl From<console_core_extensible_markup::Error> for Error {
  fn from(e: console_core_extensible_markup::Error) -> Self {
    Self::Xml(e)
  }
}

impl From<ParseIntError> for Error {
  fn from(e: ParseIntError) -> Self {
    Self::ParseIntError(e)
  }
}

impl From<ParseFloatError> for Error {
  fn from(e: ParseFloatError) -> Self {
    Self::ParseFloatError(e)
  }
}

impl From<ParseBoolError> for Error {
  fn from(e: ParseBoolError) -> Self {
    Self::ParseBoolError(e)
  }
}

impl std::error::Error for Error {}
