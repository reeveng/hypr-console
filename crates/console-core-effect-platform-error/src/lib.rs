//! Classify a platform failure without discarding its provider-specific cause.
//! Diagnostics include the operation and category. They omit paths and payloads.

#![cfg_attr(not(feature = "host"), no_std)]
#![forbid(unsafe_code)]

use console_core_never::Never;
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemError {
  AlreadyExists,
  BadResource,
  BrokenPipe,
  Busy,
  Closed,
  DeviceLost,
  Exhausted,
  Interrupted,
  InvalidInput,
  InvalidEncoding,
  IsADirectory,
  NotADirectory,
  NotConnected,
  OutOfRange,
  ReadOnlyFilesystem,
  Stale,
  StorageFull,
  TooLong,
  Unsupported,
  DirectoryNotEmpty,
  InvalidData,
  NotFound,
  PermissionDenied,
  TimedOut,
  UnexpectedEof,
  Unknown,
  WouldBlock,
  WriteZero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgumentError {
  EmptyBuffer,
  EmptyPath,
  InvalidComponent,
}

impl fmt::Display for ArgumentError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(match self {
      Self::EmptyBuffer => "a line needs a nonempty input buffer",
      Self::EmptyPath => "a relative path needs at least one component",
      Self::InvalidComponent => "expected a single child name",
    })
  }
}

impl core::error::Error for ArgumentError {}

pub trait Classify {
  fn classify(&self) -> Result<SystemError, Never>;
}

impl Classify for SystemError {
  fn classify(&self) -> Result<SystemError, Never> {
    Ok(*self)
  }
}

impl Classify for Never {
  fn classify(&self) -> Result<SystemError, Never> {
    match *self {}
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformError<E = SystemError> {
  BadArgument {
    module: &'static str,
    method: &'static str,
    reason: ArgumentError,
  },
  SystemError {
    module: &'static str,
    method: &'static str,
    kind: SystemError,
    source: E,
  },
}

impl<E: Classify> From<(&'static str, &'static str, E)> for PlatformError<E> {
  fn from((module, method, source): (&'static str, &'static str, E)) -> Self {
    let Ok(kind) = source.classify();
    Self::SystemError {
      module,
      method,
      kind,
      source,
    }
  }
}

impl<E> fmt::Display for PlatformError<E> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::BadArgument {
        module,
        method,
        reason,
      } => write!(out, "{module}.{method}: {reason}"),
      Self::SystemError {
        module,
        method,
        kind,
        ..
      } => write!(out, "{module}.{method}: {kind:?}"),
    }
  }
}

impl fmt::Display for SystemError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(out, "{self:?}")
  }
}

impl core::error::Error for SystemError {}

impl<E: core::error::Error + 'static> core::error::Error for PlatformError<E> {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      Self::BadArgument { .. } => None,
      Self::SystemError { source, .. } => Some(source),
    }
  }
}

#[cfg(feature = "host")]
impl Classify for std::io::Error {
  fn classify(&self) -> Result<SystemError, Never> {
    use std::io::ErrorKind;
    let mappings = [
      (ErrorKind::AlreadyExists, SystemError::AlreadyExists),
      (ErrorKind::NotFound, SystemError::NotFound),
      (ErrorKind::PermissionDenied, SystemError::PermissionDenied),
      (ErrorKind::DirectoryNotEmpty, SystemError::DirectoryNotEmpty),
      (ErrorKind::ResourceBusy, SystemError::Busy),
      (ErrorKind::InvalidData, SystemError::InvalidData),
      (ErrorKind::InvalidInput, SystemError::InvalidInput),
      (ErrorKind::BrokenPipe, SystemError::BrokenPipe),
      (ErrorKind::NotConnected, SystemError::NotConnected),
      (ErrorKind::Interrupted, SystemError::Interrupted),
      (ErrorKind::IsADirectory, SystemError::IsADirectory),
      (ErrorKind::NotADirectory, SystemError::NotADirectory),
      (
        ErrorKind::ReadOnlyFilesystem,
        SystemError::ReadOnlyFilesystem,
      ),
      (ErrorKind::StorageFull, SystemError::StorageFull),
      (ErrorKind::Unsupported, SystemError::Unsupported),
      (ErrorKind::TimedOut, SystemError::TimedOut),
      (ErrorKind::UnexpectedEof, SystemError::UnexpectedEof),
      (ErrorKind::WouldBlock, SystemError::WouldBlock),
      (ErrorKind::WriteZero, SystemError::WriteZero),
    ];
    let kind = self.kind();
    let found = mappings.into_iter().find(|(native, _)| *native == kind);
    Ok(match found {
      Some((_, category)) => category,
      None => SystemError::Unknown,
    })
  }
}

#[cfg(feature = "host")]
impl<E: Into<std::io::Error>> From<PlatformError<E>> for std::io::Error {
  fn from(error: PlatformError<E>) -> Self {
    match error {
      PlatformError::BadArgument { reason, .. } => {
        Self::new(std::io::ErrorKind::InvalidInput, reason)
      }
      PlatformError::SystemError { source, .. } => Into::<std::io::Error>::into(source),
    }
  }
}

#[cfg(feature = "host")]
impl Classify for console_core_bounded_reads::ReadError {
  fn classify(&self) -> Result<SystemError, Never> {
    match self {
      Self::Io(error) => error.classify(),
      Self::TooLong { .. } => Ok(SystemError::TooLong),
      Self::NotUtf8(_) => Ok(SystemError::InvalidEncoding),
    }
  }
}
