extern crate alloc;

use alloc::vec::Vec;
use core::fmt;

use console_core_geometry::Size;
use console_core_portable_network_graphics_files::PngError;

#[cfg(feature = "std")]
use console_core_joint_photographic_experts_group_files::JpegError;
#[cfg(feature = "std")]
pub use console_core_joint_photographic_experts_group_files::Quality;

#[derive(Clone, Copy)]
pub enum Encoding {
  Png,
  #[doc = "JPEG records the RGB channels. PNG also retains alpha."]
  #[cfg(feature = "std")]
  Jpeg(Quality),
}

#[derive(Debug)]
pub enum EncodeError {
  Png(PngError),
  #[cfg(feature = "std")]
  Jpeg(JpegError),
}

impl fmt::Display for EncodeError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Png(error) => fmt::Display::fmt(error, out),
      #[cfg(feature = "std")]
      Self::Jpeg(error) => fmt::Display::fmt(error, out),
    }
  }
}

impl core::error::Error for EncodeError {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    Some(match self {
      Self::Png(error) => error,
      #[cfg(feature = "std")]
      Self::Jpeg(error) => error,
    })
  }
}

#[doc = "Encode tightly packed, straight-alpha RGBA8 rows without owning the input."]
pub fn encoded(size: Size<u32>, rgba: &[u8], encoding: Encoding) -> Result<Vec<u8>, EncodeError> {
  match encoding {
    Encoding::Png => console_core_portable_network_graphics_files::encoded_rgba(size, rgba)
      .map_err(EncodeError::Png),
    #[cfg(feature = "std")]
    Encoding::Jpeg(quality) => {
      console_core_joint_photographic_experts_group_files::encoded_rgba(size, rgba, quality)
        .map_err(EncodeError::Jpeg)
    }
  }
}
