//! Linux media devices and video pipes for negotiated calls.

#![forbid(unsafe_code)]
#![cfg(target_os = "linux")]

pub mod screen;
pub mod sound;
pub use console_network_real_time_communication::{rtp, voice};

pub struct Linux;
