//! Host the session player, its queue and playback checkpoints on the session bus.

use console_music_client::answers;
use console_music_library::{Seconds, library, selection};
use console_music_playback::{art, loudness, sounding, tags};

pub mod bookmark;
pub mod bus;
pub mod playlist;
mod queue;
