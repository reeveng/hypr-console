//! Network effects for a persistent line and negotiated, encrypted media.
//! The application supplies signalling and decides when audio is permitted.
//! Linux hosts run media requests through `console_operating_system::real_time_communication`.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod rtp;
pub mod screen;
pub mod sound;
pub mod voice;

#[cfg(feature = "std")]
mod transport;
#[cfg(feature = "std")]
pub use transport::*;
