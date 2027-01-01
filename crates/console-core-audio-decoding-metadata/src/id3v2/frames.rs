//! The frames of an ID3v2 tag, read one after another out of its bytes.
//!
//! A frame is a header -- an id, a size and flags -- and a body read the way
//! its id says. How far the next frame is from this one is lofty's answer
//! rather than the size the header gave: a body read as it stands ends where
//! its reader stopped, so a URL that ends at its terminator leaves what
//! follows to be read as the next frame, while a body that had to be
//! unsynchronised or inflated is taken whole. A frame with an id that cannot
//! be one is stepped over by its size. Which faults end the whole tag and
//! which only lose the frame is the other half of what is kept: a text in an
//! encoding that does not exist ends the read, as it did.
//!
//! The frames nobody reads an item out of -- an identifier, a rating, a
//! chapter, the involved people -- are kept as the bytes they were written
//! with, so they still take their place in the tag, replace each other and
//! count as one per tag where the standard says so, without their contents
//! being taken apart.

use crate::id3v2_fields::frame_flags::{
  COMPRESSED, DATA_LENGTH_INDICATOR, ENCRYPTED, GROUPED, UNSYNCHRONISED, normalised,
};
use crate::id3v2_fields::{
  FrameFields, FrameIdentifier, FrameNameValidity, check_frame_name, read_frame_fields,
  read_frame_identifier, synchsafe_word, undo_unsynchronisation,
};
use console_core_content_types::MimeType;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_audio_decoding_interfaces::io::BufReader;
use console_core_never::Never;

use crate::bytes::{Cursor, length};
use crate::fault::{Malformed, ParseError};
use crate::id3v2::Identity;
use crate::id3v2::header::{Unsynchronisation, Version};
use crate::id3v2::timestamp::Timestamp;
use crate::picture::{Picture, PictureMime, PictureType};
use crate::text::{Decoded, Encoding, Ending, decoded, order_of, terminated_maybe_marked};

const INFLATED_LIMIT: u32 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Flags {
  pub(crate) bits: u16,
  pub(crate) group: Option<u8>,
  pub(crate) method: Option<u8>,
  pub(crate) data_length: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frame {
  pub(crate) id: String,
  pub(crate) flags: Flags,
  pub(crate) body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
  Text {
    encoding: Encoding,
    value: String,
  },
  UserText {
    encoding: Encoding,
    description: String,
    content: String,
  },
  Url(String),
  UserUrl {
    encoding: Encoding,
    description: String,
    content: String,
  },
  Comment {
    encoding: Encoding,
    language: [u8; 3],
    description: String,
    content: String,
  },
  Lyrics {
    encoding: Encoding,
    language: [u8; 3],
    description: String,
    content: String,
  },
  Picture {
    encoding: Encoding,
    description: String,
    picture: Picture,
  },
  Timestamp {
    encoding: Encoding,
    timestamp: Timestamp,
  },
  Opaque(Vec<u8>),
  Binary(Vec<u8>),
}

#[derive(PartialEq)]
enum Key<'a> {
  Text(&'a str),
  Url(&'a str),
  UserText(&'a str),
  UserUrl(&'a str),
  Comment(&'a [u8; 3], &'a str),
  Lyrics(&'a [u8; 3], &'a str),
  Whole(&'a Frame),
}

pub(crate) enum Parsed {
  Next(Frame),
  Skip,
  End,
}

enum Wrapping {
  Plain,
  Wrapped,
}

pub(crate) enum FrameContent {
  Empty,
  Present,
  Unmeasured,
}

impl From<bool> for FrameContent {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Present,
    }
  }
}

impl Frame {
  pub(crate) fn same(&self, other: &Frame) -> Result<Identity, Never> {
    let Ok(mine) = self.key();
    let Ok(theirs) = other.key();

    Ok(Identity::from(mine == theirs))
  }

  fn key(&self) -> Result<Key<'_>, Never> {
    Ok(match &self.body {
      Body::Text { .. } => Key::Text(&self.id),
      Body::Url(_) => Key::Url(&self.id),
      Body::UserText { description, .. } => Key::UserText(description),
      Body::UserUrl { description, .. } => Key::UserUrl(description),
      Body::Comment {
        language,
        description,
        ..
      } => Key::Comment(language, description),
      Body::Lyrics {
        language,
        description,
        ..
      } => Key::Lyrics(language, description),
      Body::Picture { .. } | Body::Timestamp { .. } | Body::Opaque(_) | Body::Binary(_) => {
        Key::Whole(self)
      }
    })
  }

  pub(crate) fn content_state(&self) -> Result<FrameContent, Never> {
    Ok(match &self.body {
      Body::Text { value, .. } => FrameContent::from(value.is_empty()),
      Body::UserText { content, .. }
      | Body::UserUrl { content, .. }
      | Body::Comment { content, .. }
      | Body::Lyrics { content, .. }
      | Body::Url(content) => FrameContent::from(content.is_empty()),
      Body::Picture { picture, .. } => FrameContent::from(picture.data.is_empty()),
      Body::Binary(data) => FrameContent::from(data.is_empty()),
      Body::Timestamp { .. } | Body::Opaque(_) => FrameContent::Unmeasured,
    })
  }
}

pub(crate) fn upgraded_v2(id: &str) -> Result<Option<&'static str>, Never> {
  Ok(match id {
    "BUF" => Some("RBUF"),
    "CNT" => Some("PCNT"),
    "COM" => Some("COMM"),
    "CRA" => Some("AENC"),
    "ETC" => Some("ETCO"),
    "GEO" => Some("GEOB"),
    "IPL" => Some("TIPL"),
    "MCI" => Some("MCDI"),
    "MLL" => Some("MLLT"),
    "PIC" => Some("APIC"),
    "POP" => Some("POPM"),
    "REV" => Some("RVRB"),
    "SLT" => Some("SYLT"),
    "STC" => Some("SYTC"),
    "TAL" => Some("TALB"),
    "TBP" => Some("TBPM"),
    "TCM" => Some("TCOM"),
    "TCO" => Some("TCON"),
    "TCP" => Some("TCMP"),
    "TCR" => Some("TCOP"),
    "TDY" => Some("TDLY"),
    "TEN" => Some("TENC"),
    "TFT" => Some("TFLT"),
    "TKE" => Some("TKEY"),
    "TLA" => Some("TLAN"),
    "TLE" => Some("TLEN"),
    "TMT" => Some("TMED"),
    "TOA" => Some("TOPE"),
    "TOF" => Some("TOFN"),
    "TOL" => Some("TOLY"),
    "TOR" => Some("TDOR"),
    "TOT" => Some("TOAL"),
    "TP1" => Some("TPE1"),
    "TP2" => Some("TPE2"),
    "TP3" => Some("TPE3"),
    "TP4" => Some("TPE4"),
    "TPA" => Some("TPOS"),
    "TPB" => Some("TPUB"),
    "TRC" => Some("TSRC"),
    "TRD" => Some("TDRC"),
    "TRK" => Some("TRCK"),
    "TS2" => Some("TSO2"),
    "TSA" => Some("TSOA"),
    "TSC" => Some("TSOC"),
    "TSP" => Some("TSOP"),
    "TSS" => Some("TSSE"),
    "TST" => Some("TSOT"),
    "TT1" => Some("TIT1"),
    "TT2" => Some("TIT2"),
    "TT3" => Some("TIT3"),
    "TXT" => Some("TEXT"),
    "TXX" => Some("TXXX"),
    "TYE" => Some("TDRC"),
    "UFI" => Some("UFID"),
    "ULT" => Some("USLT"),
    "WAF" => Some("WOAF"),
    "WAR" => Some("WOAR"),
    "WAS" => Some("WOAS"),
    "WCM" => Some("WCOM"),
    "WCP" => Some("WCOP"),
    "WPB" => Some("WPUB"),
    "WXX" => Some("WXXX"),
    "PCS" => Some("PCST"),
    "TCT" => Some("TCAT"),
    "TDS" => Some("TDES"),
    "TID" => Some("TGID"),
    "WFD" => Some("WFED"),
    "MVI" => Some("MVIN"),
    "MVN" => Some("MVNM"),
    "GP1" => Some("GRP1"),
    "TDR" => Some("TDRL"),
    _kept => None,
  })
}

fn upgraded_v3(id: &str) -> Result<Option<&'static str>, Never> {
  Ok(match id {
    "TORY" => Some("TDOR"),
    "TYER" => Some("TDRC"),
    "IPLS" => Some("TIPL"),
    _kept => None,
  })
}

struct Opened {
  id: Option<String>,
  size: u32,
  flags: Flags,
}

fn opened(reader: &mut Cursor<'_>, version: Version) -> Result<Option<Opened>, Never> {
  let Ok(header_bytes) = version.frame_header_bytes();
  let header = match reader.take(header_bytes) {
    Ok([0, ..]) => return Ok(None),
    Err(_short_header) => return Ok(None),
    Ok(header) => header,
  };
  let Ok(mut reader_2) = BufReader::new(header);
  let identifier = match read_frame_identifier(&mut reader_2, version) {
    Ok(identifier) => identifier,
    Err(_invalid_identifier) => return Ok(None),
  };
  opened_with_identifier(version, &mut reader_2, &identifier)
}

fn opened_with_identifier(
  version: Version,
  reader_2: &mut BufReader<'_>,
  identifier: &FrameIdentifier,
) -> Result<Option<Opened>, Never> {
  let FrameFields { size, flags } = match read_frame_fields(reader_2, version) {
    Ok(fields) => fields,
    Err(_invalid_fields) => return Ok(None),
  };
  let Ok((bytes, name_version)) = opened_name_version(version, identifier);
  let id = match std::str::from_utf8(bytes) {
    Ok(name) => {
      let Ok(spelling) = opened_spelling(name_version, name);

      Some(spelling.to_string())
    }
    Err(_not_utf8) => None,
  };
  let Ok(flags_2) = flags_of(flags, version);

  Ok(Some(Opened {
    id,
    size,
    flags: flags_2,
  }))
}

fn opened_name_version(
  version: Version,
  identifier: &FrameIdentifier,
) -> Result<(&[u8], Version), Never> {
  Ok(match (identifier, version) {
    (FrameIdentifier::Legacy(bytes), _)
    | (FrameIdentifier::Modern([bytes @ .., 0]), Version::Three) => {
      (bytes.as_slice(), Version::Two)
    }
    (FrameIdentifier::Modern(bytes), _) => (bytes.as_slice(), version),
  })
}

fn opened_spelling(name_version: Version, name: &str) -> Result<&str, Never> {
  let (name_3, upgrade) = match name_version {
    Version::Two => (name, upgraded_v2(name)),
    Version::Three => {
      let name_2 = name.trim_end_matches('\0');

      (name_2, upgraded_v3(name_2))
    }
    Version::Four => (name.trim_end_matches('\0'), Ok(None)),
  };
  let Ok(upgrade_2) = upgrade;

  Ok(match upgrade_2 {
    Some(standard) => standard,
    None => name_3,
  })
}

fn flags_of(raw: u16, version: Version) -> Result<Flags, Never> {
  let Ok(bits) = normalised(version, raw);

  let present = |bit: u16| match bits & bit {
    0 => None,
    _set => Some(0),
  };

  Ok(Flags {
    bits,
    group: present(GROUPED),
    method: present(ENCRYPTED),
    data_length: present(DATA_LENGTH_INDICATOR).map(u32::from),
  })
}

pub(crate) fn next(
  reader: &mut Cursor<'_>,
  version: Version,
  unsynchronised: Unsynchronisation,
) -> Result<Parsed, ParseError> {
  let Ok(opened) = opened(reader, version);

  let Opened {
    id,
    size,
    mut flags,
  } = match opened {
    Some(opened_2) => opened_2,
    None => return Ok(Parsed::End),
  };

  let id_3 = match id {
    Some(id_2) => id_2,
    None => {
      let Ok(_skipped) = reader.upto(u64::from(size));

      return Ok(Parsed::Skip);
    }
  };

  let Ok(validity) = check_frame_name(id_3.as_bytes());

  match (validity, size) {
    (FrameNameValidity::Invalid, _) | (FrameNameValidity::Valid, 0) => {
      let Ok(_skipped) = reader.upto(u64::from(size));

      return Ok(Parsed::Skip);
    }
    (FrameNameValidity::Valid, _) => {}
  }

  let size_2 = next_size(reader, version, unsynchronised, size, &mut flags)?;

  body(
    reader,
    Announced {
      id: id_3,
      size: size_2,
      flags,
    },
    version,
  )
}

fn next_size(
  reader: &mut Cursor<'_>,
  version: Version,
  unsynchronised: Unsynchronisation,
  size: u32,
  flags: &mut Flags,
) -> Result<u32, ParseError> {
  match (unsynchronised, version) {
    (Unsynchronisation::Applied, Version::Four) => flags.bits |= UNSYNCHRONISED,
    (Unsynchronisation::Applied, Version::Two | Version::Three)
    | (Unsynchronisation::Absent, _) => {}
  }

  announced(reader, flags, size)
}

struct Announced {
  id: String,
  size: u32,
  flags: Flags,
}

fn announced(reader: &mut Cursor<'_>, flags: &mut Flags, size: u32) -> Result<u32, ParseError> {
  let after_method = announced_after_method(reader, flags, size)?;

  let after_group = announced_after_group(reader, flags, after_method)?;

  let after_length = announced_after_length(reader, flags, after_group)?;

  match after_length {
    0 => Err(ParseError::Parse(Malformed::Frame)),
    _ => Ok(after_length),
  }
}

fn announced_after_method(
  reader: &mut Cursor<'_>,
  flags: &mut Flags,
  size: u32,
) -> Result<u32, ParseError> {
  Ok(match flags.method {
    Some(_method) => {
      let left = size.checked_sub(1).ok_or(Malformed::Frame)?;
      let method = reader.byte()?;

      flags.method = Some(method);

      left
    }
    None => size,
  })
}

fn announced_after_group(
  reader: &mut Cursor<'_>,
  flags: &mut Flags,
  after_method: u32,
) -> Result<u32, ParseError> {
  Ok(match flags.group {
    Some(_group) => {
      let left = after_method.checked_sub(1).ok_or(Malformed::Frame)?;
      let group = reader.byte()?;

      flags.group = Some(group);

      left
    }
    None => after_method,
  })
}

fn announced_after_length(
  reader: &mut Cursor<'_>,
  flags: &mut Flags,
  after_group: u32,
) -> Result<u32, ParseError> {
  Ok(match (flags.data_length, flags.bits & COMPRESSED) {
    (None, 0) => after_group,
    (Some(_), _compressed) | (None, _compressed) => {
      let left = after_group.checked_sub(4).ok_or(Malformed::Frame)?;
      let written = reader.array::<4>()?;
      let Ok(length) = synchsafe_word(written);

      flags.data_length = Some(length);

      left
    }
  })
}

fn body(
  reader: &mut Cursor<'_>,
  announced: Announced,
  version: Version,
) -> Result<Parsed, ParseError> {
  let Announced { id, size, flags } = announced;
  let Ok(rest) = reader.rest();
  let Ok(mut whole) = Cursor::new(rest);
  let Ok(within) = whole.upto(u64::from(size));

  let unwrapped = match (flags.bits & UNSYNCHRONISED, flags.bits & COMPRESSED) {
    (0, 0) => None,
    (0, _compressed) => {
      let inflated = inflated(within)?;

      Some(inflated)
    }
    (_unsynchronised, 0) => {
      let Ok(undone) = undo_unsynchronisation(within);

      Some(undone)
    }
    (_unsynchronised, _compressed) => {
      let Ok(undone) = undo_unsynchronisation(within);

      let inflated = inflated(&undone)?;

      Some(inflated)
    }
  };

  let (content, wrapping) = match &unwrapped {
    Some(unwrapped_2) => (unwrapped_2.as_slice(), Wrapping::Wrapped),
    None => (within, Wrapping::Plain),
  };

  let Ok(mut content_reader) = Cursor::new(content);
  let announced_2 = Announced { id, size, flags };

  let parsed = match flags.method {
    Some(_method) => {
      let frame = encrypted(&mut content_reader, announced_2)?;

      Ok(Some(frame))
    }
    None => parsed(&mut content_reader, announced_2, version),
  };
  let parsed_2 = parsed?;

  let Ok(whole_2) = length(within);

  let consumed = match (&parsed_2, wrapping) {
    (Some(_), Wrapping::Plain) => {
      let Ok(left) = content_reader.left();

      whole_2.within_limits_subtract(left)
    }
    (Some(_), Wrapping::Wrapped) | (None, Wrapping::Plain | Wrapping::Wrapped) => whole_2,
  };

  let Ok(_consumed) = reader.upto(consumed);

  Ok(match parsed_2 {
    Some(frame) => Parsed::Next(frame),
    None => Parsed::Skip,
  })
}

fn inflated(compressed: &[u8]) -> Result<Vec<u8>, ParseError> {
  match console_core_deflate::zlib::decode(compressed, INFLATED_LIMIT) {
    Ok(inflated) => Ok(inflated),
    Err(_damaged) => Err(ParseError::Parse(Malformed::Frame)),
  }
}

fn encrypted(reader: &mut Cursor<'_>, announced: Announced) -> Result<Frame, ParseError> {
  let Announced { id, size, flags } = announced;

  let _announced_length = flags
    .data_length
    .ok_or(ParseError::Parse(Malformed::Frame))?;

  let data = reader.take(u64::from(size))?;

  Ok(Frame {
    id,
    flags,
    body: Body::Binary(data.to_vec()),
  })
}

fn verified(byte: u8, version: Version) -> Result<Encoding, Malformed> {
  match (version, byte) {
    (Version::Two, 0 | 1) | (Version::Three | Version::Four, _) => Encoding::from_byte(byte),
    (Version::Two, _other) => Err(Malformed::Encoding),
  }
}

fn parsed(
  reader: &mut Cursor<'_>,
  announced: Announced,
  version: Version,
) -> Result<Option<Frame>, ParseError> {
  let Announced { id, flags, .. } = announced;

  let body = match id.as_str() {
    "APIC" => picture(reader, version).map(Some),
    "TXXX" => user_text(reader, version),
    "WXXX" => user_url(reader, version),
    "COMM" => language(reader, version, Value::Comment),
    "USLT" => language(reader, version, Value::Lyrics),
    "TIPL" | "TMCL" => involved(reader, version),
    "UFID" | "RVA2" | "OWNE" | "ETCO" | "PRIV" | "POPM" | "CHAP" | "CTOC" => {
      rest(reader, Retained::Opaque).map(Some)
    }
    "TDEN" | "TDOR" | "TDRC" | "TDRL" | "TDTG" => timestamp(reader),
    "GRP1" | "MVNM" | "MVIN" => text(reader, version),
    other => parsed_text(reader, version, other),
  };

  let body_2 = body?;

  Ok(body_2.map(|body_3| Frame {
    id,
    flags,
    body: body_3,
  }))
}

fn parsed_text(
  reader: &mut Cursor<'_>,
  version: Version,
  other: &str,
) -> Result<Option<Body>, Malformed> {
  match other.as_bytes() {
    [b'T', ..] => text(reader, version),
    [b'W', ..] => url(reader).map(Some),
    _binary => rest(reader, Retained::Binary).map(Some),
  }
}

enum Retained {
  Opaque,
  Binary,
}

enum Value {
  Comment,
  Lyrics,
}

fn rest(reader: &mut Cursor<'_>, kept: Retained) -> Result<Body, Malformed> {
  let Ok(bytes) = reader.rest();
  let Ok(()) = reader.finish();

  Ok(match kept {
    Retained::Opaque => Body::Opaque(bytes.to_vec()),
    Retained::Binary => Body::Binary(bytes.to_vec()),
  })
}

fn text(reader: &mut Cursor<'_>, version: Version) -> Result<Option<Body>, Malformed> {
  let byte = match reader.byte() {
    Ok(byte) => byte,
    Err(_missing_encoding) => return Ok(None),
  };
  let encoding = verified(byte, version)?;
  let Decoded { text: value, .. } = decoded(reader, encoding, Ending::Rest)?;

  Ok(Some(Body::Text { encoding, value }))
}

fn url(reader: &mut Cursor<'_>) -> Result<Body, Malformed> {
  let Decoded { text, .. } = decoded(reader, Encoding::Latin1, Ending::Terminated)?;

  Ok(Body::Url(text))
}

fn user_text(reader: &mut Cursor<'_>, version: Version) -> Result<Option<Body>, Malformed> {
  let byte = match reader.byte() {
    Ok(byte) => byte,
    Err(_missing_encoding) => return Ok(None),
  };
  let encoding = verified(byte, version)?;
  let described = decoded(reader, encoding, Ending::Terminated)?;

  let content = user_text_content(reader, encoding, &described)?;

  Ok(Some(Body::UserText {
    encoding,
    description: described.text,
    content,
  }))
}

fn user_text_content(
  reader: &mut Cursor<'_>,
  encoding: Encoding,
  described: &Decoded,
) -> Result<String, Malformed> {
  Ok(match encoding {
    Encoding::Latin1 | Encoding::Utf16BigEndian | Encoding::Utf8 => {
      let content = decoded(reader, encoding, Ending::Rest)?;

      content.text
    }
    Encoding::Utf16 => {
      let Ok(raw) = reader.rest();
      let Ok(()) = reader.finish();

      user_text_utf16(raw, described.mark)?
    }
  })
}

fn user_text_utf16(raw: &[u8], described: [u8; 2]) -> Result<String, Malformed> {
  let mark = match raw {
    [] => return Ok(String::new()),
    [0xFF, 0xFE, ..] => [0xFF, 0xFE],
    [0xFE, 0xFF, ..] => [0xFE, 0xFF],
    [_first, ..] => described,
  };

  let Ok(order) = order_of(mark);

  user_text_utf16_with_order(raw, order)
}

fn user_text_utf16_with_order(
  raw: &[u8],
  order: Option<console_core_computer_concepts::ByteOrder>,
) -> Result<String, Malformed> {
  match order {
    Some(order_2) => crate::text::utf16(raw, order_2),
    None => Err(Malformed::Text),
  }
}

fn user_url(reader: &mut Cursor<'_>, version: Version) -> Result<Option<Body>, Malformed> {
  let byte = match reader.byte() {
    Ok(byte) => byte,
    Err(_missing_encoding) => return Ok(None),
  };
  let encoding = verified(byte, version)?;
  let described = decoded(reader, encoding, Ending::Terminated)?;
  let content = decoded(reader, Encoding::Latin1, Ending::Rest)?;

  Ok(Some(Body::UserUrl {
    encoding,
    description: described.text,
    content: content.text,
  }))
}

fn language(
  reader: &mut Cursor<'_>,
  version: Version,
  said: Value,
) -> Result<Option<Body>, Malformed> {
  let byte = match reader.byte() {
    Ok(byte) => byte,
    Err(_missing_encoding) => return Ok(None),
  };
  let encoding = verified(byte, version)?;
  let language = reader.array::<3>()?;
  let described = decoded(reader, encoding, Ending::Terminated)?;

  let Ok(order) = language_order(encoding, &described);

  let content = match order {
    Some(order_2) => terminated_maybe_marked(reader, order_2),
    None => {
      let content = decoded(reader, encoding, Ending::Rest)?;

      Ok(content.text)
    }
  };
  let content_2 = content?;

  let description = described.text;

  Ok(Some(match said {
    Value::Comment => Body::Comment {
      encoding,
      language,
      description,
      content: content_2,
    },
    Value::Lyrics => Body::Lyrics {
      encoding,
      language,
      description,
      content: content_2,
    },
  }))
}

fn language_order(
  encoding: Encoding,
  described: &Decoded,
) -> Result<Option<console_core_computer_concepts::ByteOrder>, Never> {
  match encoding {
    Encoding::Utf16 => order_of(described.mark),
    Encoding::Latin1 | Encoding::Utf16BigEndian | Encoding::Utf8 => Ok(None),
  }
}

fn involved(reader: &mut Cursor<'_>, version: Version) -> Result<Option<Body>, Malformed> {
  let byte = reader.byte()?;
  let _encoding = verified(byte, version)?;

  let Ok(pairs) = reader.rest();
  let Ok(()) = reader.finish();

  Ok(match pairs {
    [] => None,
    involved_people => Some(Body::Opaque(involved_people.to_vec())),
  })
}

fn picture(reader: &mut Cursor<'_>, version: Version) -> Result<Body, Malformed> {
  let byte = reader.byte()?;
  let encoding = Encoding::from_byte(byte)?;

  let mime_type = match version {
    Version::Two => {
      let value_3 = reader.array::<3>()?;

      match value_3 {
        [b'P', b'N', b'G'] => Some(PictureMime::Media(MimeType::PNG)),
        [b'J', b'P', b'G'] => Some(PictureMime::Media(MimeType::JPEG)),
        _other => return Err(Malformed::Picture),
      }
    }
    Version::Three | Version::Four => {
      let Decoded { text: mime, .. } = decoded(reader, Encoding::Latin1, Ending::Terminated)?;

      match mime.as_str() {
        "" => None,
        media_type => {
          let Ok(mime_type) = PictureMime::from_text(media_type);

          Some(mime_type)
        }
      }
    }
  };

  picture_with_mime_type(reader, encoding, mime_type)
}

fn picture_with_mime_type(
  reader: &mut Cursor<'_>,
  encoding: Encoding,
  mime_type: Option<PictureMime>,
) -> Result<Body, Malformed> {
  let number = reader.byte()?;
  let Ok(kind) = PictureType::from_u8(number);
  let Decoded {
    text: description, ..
  } = decoded(reader, encoding, Ending::Terminated)?;
  let Ok(data) = reader.rest();
  let Ok(()) = reader.finish();

  Ok(Body::Picture {
    encoding,
    description,
    picture: Picture {
      kind,
      mime_type,
      data: data.to_vec(),
    },
  })
}

fn timestamp(reader: &mut Cursor<'_>) -> Result<Option<Body>, Malformed> {
  let byte = reader.byte()?;
  let encoding = Encoding::from_byte(byte)?;
  let Decoded { text: written, .. } = decoded(reader, encoding, Ending::Rest)?;
  let parsed = Timestamp::parse(written.as_bytes())?;

  Ok(parsed.map(|timestamp| Body::Timestamp {
    encoding,
    timestamp,
  }))
}
