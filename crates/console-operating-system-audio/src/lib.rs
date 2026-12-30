//! PipeWire playback and recording on the host.

mod pipewire;

use console_core_audio_stream_contract::{AudioRecorder, Pcm, Sample};
pub use console_core_state_machine::portable::Effect;
pub use pipewire::LocalAudio;

cfg_select! {
  target_os = "linux" => {
    pub use pipewire::streams;

    pub fn reap_cue_background(child: console_program_lifetime::Detached)
      -> Result<(), console_core_state_machine::Never>
    {
      console_operating_system::program_runtime::commands::reap_in_background(child)
    }
  }
  _ => {
    mod reaper;
    pub use reaper::reap_cue_background;
    pub mod streams {}
  }
}
