//! Audio stream decoding and file metadata. Metadata readers can be used
//! independently of the playback registry.

#[cfg(feature = "playback")]
mod opus;
#[cfg(feature = "playback")]
mod registry;

#[cfg(feature = "playback")]
pub use registry::{codec_registry, format_probe};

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
