//! The two FLAC metadata blocks that are tags. A comment block is a Vorbis
//! comment without its framing bit, and a picture block is the one layout
//! Vorbis comments carry a picture in too, which is why `vorbis` asks this
//! module for it rather than reading pictures a second way.

use std::num::NonZeroU32;

use super::{Stream, id3v2, utf8_with_replacement, vorbis};
use crate::xiph::{self, Picture};
use console_core_audio_decoding_interfaces::errors::{Error, decode_error};
use console_core_audio_decoding_interfaces::meta::{
  ColorMode, MetadataBuilder, Size, StandardTagKey, Tag, Value, Visual,
};
use console_core_byte_streams::ReadBytes;

fn media_type(bytes: &[u8]) -> Result<String, Error> {
  let mut result = String::with_capacity(bytes.len());

  for byte in bytes {
    match byte {
      0x00 => break,
      0x20..=0x7e => result.push(char::from(*byte)),
      _ => return decode_error("meta (flac): picture mime-type contains invalid characters"),
    }
  }

  Ok(result)
}

pub fn read_comment_block<B: ReadBytes>(
  reader: &mut B,
  metadata: &mut MetadataBuilder,
) -> Result<(), Error> {
  vorbis::read_comment_no_framing(reader, metadata)
}

pub fn read_picture_block<B: ReadBytes>(
  reader: &mut B,
  metadata: &mut MetadataBuilder,
) -> Result<(), Error> {
  let Picture {
    kind,
    media_type,
    description,
    width,
    height,
    bits_per_pixel,
    indexed_colours,
    data,
  } = xiph::picture(&mut Stream(reader), media_type)?;
  let Ok(desc) = utf8_with_replacement(&description);
  let Ok(description_tag) = Tag::new(
    Some(StandardTagKey::Description),
    "DESCRIPTION",
    Value::from(desc),
  );
  let tags = vec![description_tag];

  let dimensions = match (width, height) {
    (0, _) | (_, 0) => None,
    _ => Some(Size { width, height }),
  };

  let color_mode = match NonZeroU32::new(indexed_colours) {
    None => ColorMode::Discrete,
    Some(colours) => ColorMode::Indexed(colours),
  };

  let Ok(usage) = id3v2::util::apic_picture_type_to_visual_key(kind);

  let Ok(_configured_add_visual) = metadata.add_visual(Visual {
    media_type,
    dimensions,
    bits_per_pixel: NonZeroU32::new(bits_per_pixel),
    color_mode: Some(color_mode),
    usage,
    tags,
    data,
  });

  Ok(())
}
