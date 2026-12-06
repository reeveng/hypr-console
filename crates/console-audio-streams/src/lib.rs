//! Play interleaved PCM and capture WAV audio through the desktop audio service.
//!
//! Media streams and attached recordings stop when dropped. Independent
//! recordings can be finished from another invocation by process descriptor.

mod cue;
mod pipewire;

pub use console_core_state_machine::portable::{Effect, run_shared};
pub use cue::{CueError, CuePlayback, VolumePreview, play_cue};
pub use pipewire::{AudioRecorder, LocalAudio, record_wav};

#[cfg(target_os = "linux")]
pub use pipewire::{
  AttachedAudio, Media, PlaybackApp, PlaybackStream, Recording, finish_recording, play_stream,
};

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
