//! Faults reported by every byte source. Hosted adapters preserve their I/O causes.

use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceErrorKind {
  InvalidInput,
  IsADirectory,
  OutOfMemory,
  PermissionDenied,
  UnexpectedEof,
  WouldBlock,
  Other,
}

#[derive(Debug)]
pub struct SourceError {
  kind: SourceErrorKind,
  #[cfg(feature = "std")]
  cause: Option<std::io::Error>,
}

impl SourceError {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "this accessor mirrors std::io::Error::kind so readers can classify an I/O failure"
    )
  )]
  pub const fn kind(&self) -> SourceErrorKind {
    self.kind
  }
}

impl From<SourceErrorKind> for SourceError {
  fn from(kind: SourceErrorKind) -> Self {
    Self {
      kind,
      #[cfg(feature = "std")]
      cause: None,
    }
  }
}

impl fmt::Display for SourceError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    #[cfg(feature = "std")]
    match &self.cause {
      Some(fault) => return fmt::Display::fmt(fault, to),
      None => {}
    }

    to.write_str(match self.kind {
      SourceErrorKind::InvalidInput => "the byte source request is invalid",
      SourceErrorKind::IsADirectory => "the byte source is a directory",
      SourceErrorKind::OutOfMemory => "the read buffer could not be allocated",
      SourceErrorKind::PermissionDenied => "access to the byte source was denied",
      SourceErrorKind::UnexpectedEof => "the byte source ends before the requested range",
      SourceErrorKind::WouldBlock => "the byte source is busy",
      SourceErrorKind::Other => "the byte source could not be read",
    })
  }
}

impl core::error::Error for SourceError {
  #[cfg(feature = "std")]
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    let cause: &(dyn core::error::Error + 'static) = self.cause.as_ref()?;

    Some(cause)
  }
}

#[cfg(feature = "std")]
impl From<std::io::Error> for SourceError {
  fn from(cause: std::io::Error) -> Self {
    use std::io::ErrorKind;

    let native_kind = cause.kind();
    let known = [
      (ErrorKind::InvalidInput, SourceErrorKind::InvalidInput),
      (ErrorKind::IsADirectory, SourceErrorKind::IsADirectory),
      (ErrorKind::OutOfMemory, SourceErrorKind::OutOfMemory),
      (
        ErrorKind::PermissionDenied,
        SourceErrorKind::PermissionDenied,
      ),
      (ErrorKind::UnexpectedEof, SourceErrorKind::UnexpectedEof),
      (ErrorKind::WouldBlock, SourceErrorKind::WouldBlock),
    ];
    let kind = match known.into_iter().find(|(host, _)| *host == native_kind) {
      Some((_, portable)) => portable,
      None => SourceErrorKind::Other,
    };

    Self {
      kind,
      cause: Some(cause),
    }
  }
}

#[cfg(feature = "std")]
impl From<SourceError> for std::io::Error {
  fn from(error: SourceError) -> Self {
    use std::io::ErrorKind;

    let kind = match error.kind {
      SourceErrorKind::InvalidInput => ErrorKind::InvalidInput,
      SourceErrorKind::IsADirectory => ErrorKind::IsADirectory,
      SourceErrorKind::OutOfMemory => ErrorKind::OutOfMemory,
      SourceErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
      SourceErrorKind::UnexpectedEof => ErrorKind::UnexpectedEof,
      SourceErrorKind::WouldBlock => ErrorKind::WouldBlock,
      SourceErrorKind::Other => ErrorKind::Other,
    };

    match error.cause {
      Some(native) => native,
      None => Self::from(kind),
    }
  }
}
