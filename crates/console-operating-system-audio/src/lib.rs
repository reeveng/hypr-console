//! PipeWire playback and recording on the host.

mod pipewire;

use console_core_audio_stream_contract::{AudioRecorder, Pcm, Sample};
pub use console_core_state_machine::portable::Effect;
pub use pipewire::{CueChild, LocalAudio};

cfg_select! {
  target_os = "linux" => {
    pub use pipewire::streams;
  }
  _ => {
    mod reaper;
    pub mod streams {}
  }
}
