#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod exploration;
#[cfg(feature = "alloc")]
mod interleavings;
#[cfg(feature = "alloc")]
mod transcript;

#[cfg(feature = "alloc")]
pub use interleavings::{ExplorationError, interleavings};
#[cfg(feature = "alloc")]
pub use transcript::{Observation, Step, Trace, Transcript, run, run_from, verify};
