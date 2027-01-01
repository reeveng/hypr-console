//! Play interleaved PCM and capture WAV audio through the desktop audio service.
//!
//! Media streams and attached recordings stop when dropped. Independent
//! recordings can be finished from another invocation by process descriptor.

mod cue;

pub use console_core_audio_stream_contract::{AudioRecorder, Pcm, Sample, record_wav};
pub use console_core_state_machine::portable::{Effect, run_shared};
pub use console_operating_system_audio::{CueChild, LocalAudio};
#[allow(
  unused_imports,
  reason = "only hosts with media stream support export these operations"
)]
pub use console_operating_system_audio::streams::*;
pub use cue::{CueError, CuePlayback, VolumePreview, play_cue};
