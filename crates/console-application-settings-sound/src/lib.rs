pub mod command;
mod contract;
mod linux;
mod microphone;
mod page;
mod playback;
pub mod preferences;
mod preview;
pub mod rocker;
pub mod rows;
pub mod sound;

pub use page::{page, page_with};
pub use preferences::Band;

pub mod microphone_contract {
  pub use console_core_audio_stream_contract::microphone::*;
}

pub use contract::*;
