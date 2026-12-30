//! Shared text styles for reading books and notes.

#[cfg(feature = "desktop")]
pub mod appearance;
#[cfg(feature = "desktop")]
pub mod input;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
  Body,
  Heading,
}
