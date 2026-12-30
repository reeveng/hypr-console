//! Use the native kernel's input implementation on ConsoleOS.

#![no_std]
#![forbid(unsafe_code)]

pub use console_kernel::usb_keyboard::{BootReport, Endpoint, KeyChange, KeyQueue, Shift};

mod turn;
pub use turn::Turn;

pub mod clipboard;
pub mod controllers;
pub mod controls;
pub mod tablet;
