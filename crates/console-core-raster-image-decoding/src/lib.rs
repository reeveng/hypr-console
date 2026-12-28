//! Format-specific codecs behind shared raster decode and encode entry points.
//!
//! The rendering policy distinguishes embedded images from standalone pictures.
//! Embedded JPEGs use their stored orientation and GIFs use the first frame's
//! rectangle. Standalone JPEGs honor orientation and can decode at reduced size.

#![no_std]
#![forbid(unsafe_code)]

mod encoding;
#[cfg(feature = "std")]
mod execution;

use console_core_geometry::Size;
use console_core_pixel_buffers::PackedPixels;

pub use console_core_picture_sizes::format;
#[cfg(feature = "std")]
pub use console_core_webp_files::Receiver;
#[cfg(feature = "std")]
pub use encoding::Quality;
pub use encoding::{EncodeError, Encoding, encoded};
#[cfg(feature = "std")]
pub use execution::{DecodeExecutor, Serial, decoded_webp_bands, decoded_with};

pub type Format = console_core_picture_sizes::PictureFormat;

#[derive(Debug)]
pub enum DecodeError {
  Jpeg(console_core_joint_photographic_experts_group_files::JpegError),
  Png(console_core_portable_network_graphics_files::PngError),
  Gif(console_core_graphics_interchange_format_files::GifError),
  Webp(console_core_webp_files::WebpError),
}

impl core::fmt::Display for DecodeError {
  fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      Self::Jpeg(error) => write!(out, "JPEG: {error}"),
      Self::Png(error) => write!(out, "PNG: {error}"),
      Self::Gif(error) => write!(out, "GIF: {error}"),
      Self::Webp(error) => write!(out, "WebP: {error}"),
    }
  }
}

impl core::error::Error for DecodeError {}

pub enum DecodeMode {
  Embedded,
  Standalone { covering: Size<u32> },
}

#[derive(Default)]
struct Spreads<'a> {
  jpeg: Option<console_core_joint_photographic_experts_group_files::Spread<'a>>,
  webp: Option<console_core_webp_files::Spread<'a>>,
}

pub fn measured(format: Format, bytes: &[u8]) -> Result<Size<u32>, DecodeError> {
  match format {
    Format::Jpeg => console_core_joint_photographic_experts_group_files::measured(bytes)
      .map_err(DecodeError::Jpeg),
    Format::Png => {
      console_core_portable_network_graphics_files::measured(bytes).map_err(DecodeError::Png)
    }
    Format::Gif => {
      console_core_graphics_interchange_format_files::measured(bytes).map_err(DecodeError::Gif)
    }
    Format::Webp => console_core_webp_files::measured(bytes).map_err(DecodeError::Webp),
  }
}

pub fn decoded(
  format: Format,
  bytes: &[u8],
  rendering: DecodeMode,
) -> Result<PackedPixels, DecodeError> {
  decode(format, bytes, rendering, Spreads::default())
}

fn decode(
  format: Format,
  bytes: &[u8],
  rendering: DecodeMode,
  spreads: Spreads<'_>,
) -> Result<PackedPixels, DecodeError> {
  match format {
    Format::Jpeg => match rendering {
      DecodeMode::Embedded => {
        console_core_joint_photographic_experts_group_files::decoded_as_stored(bytes)
      }
      DecodeMode::Standalone { covering } => decode_jpeg(bytes, &spreads, covering),
    }
    .map_err(DecodeError::Jpeg),
    Format::Png => {
      use console_core_portable_network_graphics_files::Reduction;
      let reduction = match rendering {
        DecodeMode::Embedded => Reduction::HighByte,
        DecodeMode::Standalone { .. } => Reduction::Nearest,
      };
      console_core_portable_network_graphics_files::decoded_rgba(bytes, reduction)
        .map_err(DecodeError::Png)
    }
    Format::Gif => match rendering {
      DecodeMode::Embedded => {
        console_core_graphics_interchange_format_files::decoded_frame(bytes)
      }
      DecodeMode::Standalone { .. } => {
        console_core_graphics_interchange_format_files::decoded(bytes)
      }
    }
    .map_err(DecodeError::Gif),
    Format::Webp => decode_webp(bytes, rendering, spreads),
  }
}

fn decode_jpeg(
  bytes: &[u8],
  spreads: &Spreads<'_>,
  covering: Size<u32>,
) -> Result<PackedPixels, console_core_joint_photographic_experts_group_files::JpegError> {
  match spreads.jpeg {
    Some(spread) => {
      console_core_joint_photographic_experts_group_files::decoded_spread(bytes, covering, spread)
    }
    None => console_core_joint_photographic_experts_group_files::decoded(bytes, covering),
  }
}

fn decode_webp(
  bytes: &[u8],
  rendering: DecodeMode,
  spreads: Spreads<'_>,
) -> Result<PackedPixels, DecodeError> {
  match (rendering, spreads.webp) {
    (DecodeMode::Standalone { .. }, Some(spread)) => {
      console_core_webp_files::decoded_spread(bytes, spread)
    }
    (DecodeMode::Embedded, _) | (DecodeMode::Standalone { .. }, None) => {
      console_core_webp_files::decoded(bytes)
    }
  }
  .map_err(DecodeError::Webp)
}
