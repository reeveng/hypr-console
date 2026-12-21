//! Read movie containers and video headers. The default decoders also turn
//! compressed packets into frames in presentation order.

#[cfg(feature = "decoders")]
mod decoder;
#[cfg(feature = "decoders")]
mod frame;

#[cfg(feature = "decoders")]
pub use decoder::{Codec, DecodeFault, Decoder};
#[cfg(feature = "decoders")]
pub use frame::{Colour, Decoded, Matrix, Planes, Range, Strides};

pub mod base_media {
  pub use console_core_video_decoding_base_media_container::{
    CodecConfig, Error, Mp4File, Track, TrackKind, open,
  };
}

pub mod matroska {
  pub use console_core_video_decoding_matroska_container::{
    Codec, Error, MkvFile, Track, TrackKind, open,
  };
}

pub mod vp9 {
  pub use console_core_video_decoding_vp9::{KeyframeInfo, keyframe_info};
}
