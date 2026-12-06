//! The month, over the desktop, from the clock on the bar.
//!
//! `month` handles month navigation and which days to highlight. A calendar
//! source supplies the local date and localized month grids. The desktop
//! card uses the same model for drawing weeks and opening neighboring months.

#![cfg_attr(not(any(feature = "desktop", test)), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "desktop")]
pub mod card;
#[cfg(all(feature = "desktop", target_os = "linux"))]
mod linux;
pub mod month;

#[cfg(feature = "desktop")]
pub use card::{COMMAND, WHO, card, card_with, door};
