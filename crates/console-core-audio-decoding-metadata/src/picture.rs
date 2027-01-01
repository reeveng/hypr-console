//! A picture a tag carries: what it shows, the format its bytes are in, and
//! the bytes.
//!
//! The kinds are the twenty-one ID3v2 numbers, which FLAC and Vorbis comments
//! borrowed, and a number past them is kept as itself rather than turned into
//! one of them. A format is read off the MIME type as lofty read it, so the
//! five image formats a tag usually holds have names and anything else keeps
//! the words it was written with. A FLAC picture block -- which a Vorbis
//! comment also carries, written out in base64 -- is read here because both
//! of them hold one.

use console_core_content_types::MimeType;
use console_core_never::Never;

use crate::bytes::Cursor;
use crate::fault::Malformed;
use crate::xiph;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureType {
  Other,
  Icon,
  OtherIcon,
  CoverFront,
  CoverBack,
  Leaflet,
  Media,
  LeadArtist,
  Artist,
  Conductor,
  Band,
  Composer,
  Lyricist,
  RecordingLocation,
  DuringRecording,
  DuringPerformance,
  ScreenCapture,
  BrightFish,
  Illustration,
  BandLogo,
  PublisherLogo,
  Undefined(u8),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PictureMime {
  Media(MimeType),
  Unrecognized(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Picture {
  pub kind: PictureType,
  pub mime_type: Option<PictureMime>,
  pub data: Vec<u8>,
}

impl PictureType {
  pub fn from_u8(number: u8) -> Result<PictureType, Never> {
    Ok(match number {
      0 => PictureType::Other,
      1 => PictureType::Icon,
      2 => PictureType::OtherIcon,
      3 => PictureType::CoverFront,
      4 => PictureType::CoverBack,
      5 => PictureType::Leaflet,
      6 => PictureType::Media,
      7 => PictureType::LeadArtist,
      8 => PictureType::Artist,
      9 => PictureType::Conductor,
      10 => PictureType::Band,
      11 => PictureType::Composer,
      12 => PictureType::Lyricist,
      13 => PictureType::RecordingLocation,
      14 => PictureType::DuringRecording,
      15 => PictureType::DuringPerformance,
      16 => PictureType::ScreenCapture,
      17 => PictureType::BrightFish,
      18 => PictureType::Illustration,
      19 => PictureType::BandLogo,
      20 => PictureType::PublisherLogo,
      undefined => PictureType::Undefined(undefined),
    })
  }

  pub fn as_u8(self) -> Result<u8, Never> {
    Ok(match self {
      PictureType::Other => 0,
      PictureType::Icon => 1,
      PictureType::OtherIcon => 2,
      PictureType::CoverFront => 3,
      PictureType::CoverBack => 4,
      PictureType::Leaflet => 5,
      PictureType::Media => 6,
      PictureType::LeadArtist => 7,
      PictureType::Artist => 8,
      PictureType::Conductor => 9,
      PictureType::Band => 10,
      PictureType::Composer => 11,
      PictureType::Lyricist => 12,
      PictureType::RecordingLocation => 13,
      PictureType::DuringRecording => 14,
      PictureType::DuringPerformance => 15,
      PictureType::ScreenCapture => 16,
      PictureType::BrightFish => 17,
      PictureType::Illustration => 18,
      PictureType::BandLogo => 19,
      PictureType::PublisherLogo => 20,
      PictureType::Undefined(number) => number,
    })
  }
}

impl PictureMime {
  pub fn from_text(text: &str) -> Result<Self, Never> {
    let common = match text.to_lowercase().as_str() {
      "image/jpeg" | "image/jpg" => Some(MimeType::JPEG),
      "image/png" => Some(MimeType::PNG),
      "image/tiff" => Some(MimeType::TIFF),
      "image/bmp" => Some(MimeType::BMP),
      "image/gif" => Some(MimeType::GIF),
      _named => None,
    };
    let Ok(detected) = MimeType::parse(text);

    Ok(match common.or(detected) {
      Some(mime) => Self::Media(mime),
      None => Self::Unrecognized(text.to_string()),
    })
  }

  pub fn as_text(&self) -> Result<&str, Never> {
    Ok(match self {
      Self::Media(mime) => mime.as_ref(),
      Self::Unrecognized(text) => text,
    })
  }

  pub(crate) fn sniffed(data: &[u8]) -> Result<Self, Never> {
    Ok(match data {
      [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Self::Media(MimeType::PNG),
      [0xFF, 0xD8, ..] => Self::Media(MimeType::JPEG),
      [b'G', b'I', b'F', 0x38, 0x37 | 0x39, 0x61, ..] => Self::Media(MimeType::GIF),
      [b'B', b'M', ..] => Self::Media(MimeType::BMP),
      [b'I', b'I', b'*', 0x00, ..] | [b'M', b'M', 0x00, b'*', ..] => Self::Media(MimeType::TIFF),
      _unknown => Self::Unrecognized(String::from("image/")),
    })
  }
}

pub(crate) fn from_flac_block(content: &[u8]) -> Result<Picture, Malformed> {
  let Ok(mut reader) = Cursor::new(content);
  let Ok(size) = reader.left();

  match size {
    0..=31 => return Err(Malformed::Picture),
    _has_header => {}
  }

  let xiph::Picture {
    kind,
    media_type,
    description: _description,
    width: _width,
    height: _height,
    bits_per_pixel: _bits_per_pixel,
    indexed_colours: _indexed_colours,
    data,
  } = xiph::picture(&mut reader, flac_mime)?;
  let [.., number] = kind.to_be_bytes();
  let Ok(kind_2) = PictureType::from_u8(number);

  Ok(Picture {
    kind: kind_2,
    mime_type: media_type,
    data: data.to_vec(),
  })
}

fn flac_mime(bytes: &[u8]) -> Result<Option<PictureMime>, Malformed> {
  let mime = match std::str::from_utf8(bytes) {
    Ok(mime) => mime.trim_end_matches('\0'),
    Err(_not_utf8) => return Err(Malformed::Text),
  };

  Ok(match mime {
    "" => None,
    media_type => {
      let Ok(mime_type) = PictureMime::from_text(media_type);

      Some(mime_type)
    }
  })
}
