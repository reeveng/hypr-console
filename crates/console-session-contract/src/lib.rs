//! The desktop entry selected by a login provider.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use console_core_never::Never;

pub const DESKTOP_ENTRY: &str = "console.desktop";

pub trait LoginBackend {
  fn next_entry(&mut self) -> Result<String, Never>;
}
