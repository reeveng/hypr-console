//! Use the native kernel's display implementation on ConsoleOS.

#![no_std]
#![forbid(unsafe_code)]

pub use console_kernel::screen::*;

mod drawing;
pub use drawing::Frame;
pub mod collaboration;
