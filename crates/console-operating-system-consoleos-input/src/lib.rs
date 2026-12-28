//! Use the native kernel's input implementation on ConsoleOS.

#![no_std]
#![forbid(unsafe_code)]

pub use console_kernel::usb_keyboard::*;

pub mod clipboard;
pub mod tablet;
pub mod controls;
