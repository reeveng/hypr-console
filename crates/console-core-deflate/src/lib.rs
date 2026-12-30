//! Shared DEFLATE compression and bounded decompression.
//!
//! ZIP entries, PNG images, and embedded glyph bitmaps use the same compression
//! format. The encoder and decoder live here independently of those containers.
//! Raw RFC 1951 streams use [`deflate`] and [`inflate`]; [`zlib`] adds RFC 1950
//! headers and verifies the Adler-32 checksum. [`gzip`] reads RFC 1952 members.
//! Every decode has an output limit.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod deflate;
pub mod gzip;
mod inflate;
pub mod zlib;

pub use deflate::deflate;
pub use inflate::inflate;

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DeflateError {
    Truncated => "the compressed stream ends before it is complete",
    Corrupt => "the compressed stream is damaged",
    OutputLimitExceeded => "the stream exceeds its output limit",
    TooLarge => "the stream is larger than four gigabytes",
    Uncoded => "a symbol has no compression code",
    UnsupportedDictionary => "preset compression dictionaries are unsupported",
    ChecksumMismatch => "the decompressed bytes do not match their checksum",
  }
}

impl core::error::Error for DeflateError {}
