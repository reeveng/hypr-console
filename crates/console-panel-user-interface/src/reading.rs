//! Shared text styles for reading books and notes.

#[cfg(feature = "desktop")]
pub mod appearance;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
  Body,
  Heading,
}
