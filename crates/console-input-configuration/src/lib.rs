//! Resolve application commands against physical keys independently of text entry.

#![cfg_attr(not(feature = "bindings"), no_std)]
#![forbid(unsafe_code)]

pub use console_operating_system_keyboard::{layout, lookup};

#[cfg(feature = "bindings")]
pub mod application;
#[cfg(feature = "bindings")]
pub mod bindings;
#[cfg(feature = "panel")]
pub mod panel;
