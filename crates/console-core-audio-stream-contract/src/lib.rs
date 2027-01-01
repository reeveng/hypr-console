//! PCM streams and the effect for starting an independent audio recording.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod microphone;

#[cfg(feature = "std")]
use std::io;
#[cfg(feature = "std")]
use std::path::Path;

#[cfg(feature = "std")]
use console_core_state_machine::portable::Effect;

#[cfg(feature = "std")]
pub trait AudioRecorder {
  type Recording;

  fn record_wav(&mut self, format: Pcm, output: &Path) -> io::Result<Self::Recording>;
}

#[cfg(feature = "std")]
#[must_use = "this effect does nothing until it is run"]
pub fn record_wav<Recorder: AudioRecorder>(
  format: Pcm,
  output: &Path,
) -> impl Effect<Recorder::Recording, io::Error, Recorder> {
  move |recorder: &mut Recorder| recorder.record_wav(format, output)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
  I16,
  F32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
  pub rate_hz: u32,
  pub channels: u32,
  pub sample: Sample,
}
