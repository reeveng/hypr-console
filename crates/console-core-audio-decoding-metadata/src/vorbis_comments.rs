//! The length-prefixed UTF-8 fields shared by FLAC, Vorbis and Opus.

use console_core_bytes::base64;

use crate::bytes::Cursor;
use crate::fault::Malformed;
use crate::keys;
use crate::picture;
use crate::tag::{Tag, TagType};
use crate::xiph;

#[derive(Clone, Copy)]
enum Attachment {
  PictureBlock,
  CoverArt,
}

const ATTACHMENTS: [(&str, Attachment); 2] = [
  ("METADATA_BLOCK_PICTURE", Attachment::PictureBlock),
  ("COVERART", Attachment::CoverArt),
];

fn attachment(tag: &mut Tag, (key, value): (&str, &str)) -> Result<(), Malformed> {
  let kind = ATTACHMENTS
    .iter()
    .find(|(spelling, _)| key.eq_ignore_ascii_case(spelling))
    .map(|(_, attachment)| *attachment);

  let picture = match kind {
    Some(Attachment::PictureBlock) => {
      let decoded =
        base64::decode_padded(value.as_bytes()).map_err(|_invalid| Malformed::Picture)?;

      picture::from_flac_block(&decoded)?
    }
    Some(Attachment::CoverArt) => {
      let decoded =
        base64::decode_padded(value.as_bytes()).map_err(|_invalid| Malformed::Picture)?;
      let Ok(data) = decoded.into_vec();
      let Ok(mime_type) = picture::PictureMime::sniffed(&data);

      picture::Picture {
        kind: picture::PictureType::Other,
        mime_type: Some(mime_type),
        data,
      }
    }
    None => return Ok(()),
  };

  tag.pictures.push(picture);

  Ok(())
}

pub(crate) fn read(content: &[u8]) -> Result<Tag, Malformed> {
  let Ok(mut reader) = Cursor::new(content);
  let Ok(mut tag) = Tag::new(TagType::VorbisComments);

  xiph::comments(&mut reader, &mut tag, |collected, bytes| {
    let text = crate::text::utf8(bytes)?;

    match text.split_once('=') {
      Some((key, value)) => {
        let Ok(known) = keys::named(keys::VORBIS_COMMENTS, key);

        match known {
          Some(key_2) => {
            let Ok(()) = collected.push_text(key_2, value.to_string());
          }
          None => attachment(collected, (key, value))?,
        }
      }
      None => {}
    }

    Ok(())
  })?;

  Ok(tag)
}
