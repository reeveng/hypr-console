//! Audio stream decoding and file metadata. Metadata readers can be used
//! independently of the playback registry.

#[cfg(feature = "playback")]
mod opus_registry;

#[cfg(feature = "opus")]
pub mod opus {
  pub use console_core_audio_decoding_opus::{Decoder, Error};
}

#[cfg(feature = "playback")]
mod registry;

#[cfg(feature = "playback")]
pub use registry::{codec_registry, format_probe};

/// Audio from an indexed movie. Playback keeps its own cursor so a seek or
/// output recovery leaves other readers of the same movie undisturbed.
#[cfg(feature = "playback")]
pub mod soundtrack {
  use super::core::errors::Result;
  use super::core::formats::{Packet, Track};
  use super::core::units::Time;

  pub use console_core_audio_decoding_base_media_container::base_media_parameters;
  pub use console_core_audio_decoding_matroska_container::{
    AudioDescription, matroska_parameters,
  };

  #[derive(Debug, Clone, Copy)]
  pub struct Cursor {
    pub track: u32,
    pub sample: u32,
  }

  pub struct Selection {
    pub track: Track,
    pub first_sample: u32,
  }

  pub trait Soundtrack: Send + Sync {
    fn select(&self, from: Time) -> Result<Option<Selection>>;
    fn packet(&self, at: Cursor) -> Result<Packet>;
  }
}

pub mod core {
  pub use console_core_audio_decoding_interfaces::*;
}

#[cfg(feature = "metadata")]
pub mod metadata {
  pub use console_core_audio_decoding_metadata::{
    FileEncodingError, FileParseError, FileType, ItemKey, Malformed, Picture, PictureMime,
    PictureType, Tag, TagItem, TagType, TaggedFile, read, tagged_wave,
  };
}
