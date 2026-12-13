//! PipeWire playback and recording on the host.

mod pipewire;
mod reaper;

use console_core_audio_stream_contract::{AudioRecorder, Pcm, Sample};
pub use console_core_state_machine::portable::Effect;
pub use pipewire::LocalAudio;
pub use reaper::reap_cue_background;

pub mod streams {
  #[cfg(target_os = "linux")]
  pub use super::pipewire::{
    AttachedAudio, Media, PlaybackApp, PlaybackStream, Recording, finish_recording, play_stream,
  };
}

#[cfg(target_os = "linux")]
use streams::PlaybackApp;
