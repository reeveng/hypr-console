//! Camera snapshots are encoded here and handed to the supplied picture saver.

#![no_std]
#![forbid(unsafe_code)]

use core::fmt;

use console_core_geometry::Size;
use console_core_raster_image_decoding::{EncodeError, Encoding, encoded};

#[derive(Debug)]
pub enum PhotoError<SaveError> {
  Encode(EncodeError),
  Save(SaveError),
}

impl<SaveError: fmt::Display> fmt::Display for PhotoError<SaveError> {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Encode(fault) => write!(out, "encoding the photo: {fault}"),
      Self::Save(fault) => write!(out, "storing the photo: {fault}"),
    }
  }
}

pub fn save_photo<Output, SaveError>(
  size: Size<u32>,
  rgba: &[u8],
  save: impl FnOnce(&[u8]) -> Result<Output, SaveError>,
) -> Result<Output, PhotoError<SaveError>> {
  let png = encoded(size, rgba, Encoding::Png).map_err(PhotoError::Encode)?;

  save(&png).map_err(PhotoError::Save)
}
