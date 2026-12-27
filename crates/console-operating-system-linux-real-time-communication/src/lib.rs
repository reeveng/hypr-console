//! Linux media devices and video pipes for negotiated calls.

#![forbid(unsafe_code)]
#![cfg(target_os = "linux")]

pub mod screen;
pub mod sound;

pub struct Linux;
