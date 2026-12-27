//! Local audio playback, decoding, artwork and loudness analysis.

use console_music_library::{Seconds, library};

pub mod art;
pub mod decoding;
pub mod loudness;
pub mod sounding;
mod stretching;
pub mod tags;
