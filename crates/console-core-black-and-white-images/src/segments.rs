use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsAdd;

use console_core_facsimile_images::Color;
use console_core_geometry::Size;

use crate::error::DecodeError;
use crate::reading::Reader;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
  Intermediate,
  Immediate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
  SymbolDictionary,
  TextRegion(Placement),
  PatternDictionary,
  HalftoneRegion(Placement),
  GenericRegion(Placement),
  RefinementRegion(Placement),
  PageInformation,
  EndOfPage,
  EndOfStripe,
  EndOfFile,
  Profiles,
  Tables,
  ColourPalette,
  Extension,
}

impl Kind {
  fn from_value(value: u8) -> Result<Kind, DecodeError> {
    match value {
      0 => Ok(Kind::SymbolDictionary),
      4 => Ok(Kind::TextRegion(Placement::Intermediate)),
      6 | 7 => Ok(Kind::TextRegion(Placement::Immediate)),
      16 => Ok(Kind::PatternDictionary),
      20 => Ok(Kind::HalftoneRegion(Placement::Intermediate)),
      22 | 23 => Ok(Kind::HalftoneRegion(Placement::Immediate)),
      36 => Ok(Kind::GenericRegion(Placement::Intermediate)),
      38 | 39 => Ok(Kind::GenericRegion(Placement::Immediate)),
      40 => Ok(Kind::RefinementRegion(Placement::Intermediate)),
      42 | 43 => Ok(Kind::RefinementRegion(Placement::Immediate)),
      48 => Ok(Kind::PageInformation),
      49 => Ok(Kind::EndOfPage),
      50 => Ok(Kind::EndOfStripe),
      51 => Ok(Kind::EndOfFile),
      52 => Ok(Kind::Profiles),
      53 => Ok(Kind::Tables),
      54 => Ok(Kind::ColourPalette),
      62 => Ok(Kind::Extension),
      _ => Err(DecodeError::UnknownSegmentType),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Length {
  Known(u32),
  Unknown,
}

#[derive(Debug, Clone)]
pub(crate) struct Header {
  pub(crate) number: u32,
  pub(crate) kind: Kind,
  pub(crate) refers: Vec<u32>,
  pub(crate) length: Length,
}

#[derive(Debug)]
pub(crate) struct Segment<'a> {
  pub(crate) header: Header,
  pub(crate) data: &'a [u8],
}

fn referred_count(reader: &mut Reader<'_>, byte: u8) -> Result<u32, DecodeError> {
  let short = byte.wrapping_shr(5) & 0x07;

  match short {
    5 | 6 => Err(DecodeError::InvalidReferredCount),
    7 => referred_count_reader(reader, byte),
    count => Ok(u32::from(count)),
  }
}

fn referred_count_reader(reader: &mut Reader<'_>, byte: u8) -> Result<u32, DecodeError> {
  let rest = reader.bytes(3)?;
  let count = match rest {
    [a, b, c] => u32::from_be_bytes([byte & 0x1F, *a, *b, *c]),
    _ => return Err(DecodeError::EndOfData),
  };

  reader.skip(count.within_limits_add(1).div_ceil(8))?;

  Ok(count)
}

fn referred(reader: &mut Reader<'_>, number: u32) -> Result<u32, DecodeError> {
  match (number <= 256, number <= 65_536) {
    (true, _) => {
      let narrow = reader.byte()?;

      Ok(u32::from(narrow))
    }
    (false, true) => {
      let wide = reader.u16()?;

      Ok(u32::from(wide))
    }
    (false, false) => reader.u32(),
  }
}

fn parse_header(reader: &mut Reader<'_>) -> Result<Header, DecodeError> {
  let number = reader.u32()?;
  let flags = reader.byte()?;
  let (kind, count) = parse_kind(reader, flags)?;
  let mut refers = Vec::new();

  for _referred in 0..count {
    let found = referred(reader, number)?;

    match ::core::cmp::PartialOrd::partial_cmp(&(found), &(number)) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        return Err(DecodeError::InvalidReference);
      }
      Some(::core::cmp::Ordering::Less) | None => refers.push(found),
    }
  }

  let length = parse_segment_length(reader, flags)?;

  Ok(Header {
    number,
    kind,
    refers,
    length,
  })
}

fn parse_segment_length(reader: &mut Reader<'_>, flags: u8) -> Result<Length, DecodeError> {
  let raw = parse_flags(reader, flags)?;
  Ok(match raw {
    0xFFFF_FFFF => Length::Unknown,
    known => Length::Known(known),
  })
}

fn parse_kind(reader: &mut Reader<'_>, flags: u8) -> Result<(Kind, u32), DecodeError> {
  let kind = Kind::from_value(flags & 0x3F)?;
  let byte = reader.byte()?;
  let count = referred_count(reader, byte)?;
  Ok((kind, count))
}

fn parse_flags(reader: &mut Reader<'_>, flags: u8) -> Result<u32, DecodeError> {
  match flags & 0x40 {
    0 => {
      let _association = reader.byte()?;
    }
    _ => {
      let _association = reader.u32()?;
    }
  }

  reader.u32()
}

fn unknown_length(reader: &Reader<'_>) -> Result<u32, DecodeError> {
  let tail = reader.tail()?;
  let flags = tail.get(17).copied().ok_or(DecodeError::EndOfData)?;
  let Ok(marker) = unknown_length_marker(flags);
  let scanned = tail.get(18..).ok_or(DecodeError::EndOfData)?;
  let found = scanned
    .windows(6)
    .zip(0u32..)
    .find(|(window, _at)| window.starts_with(&marker));
  let (_window, at) = found.ok_or(DecodeError::MissingEndMarker)?;

  Ok(at.within_limits_add(18).within_limits_add(6))
}

fn unknown_length_marker(flags: u8) -> Result<[u8; 2], console_core_never::Never> {
  let marker: [u8; 2] = match flags & 1 {
    0 => [0xFF, 0xAC],
    _ => [0x00, 0x00],
  };
  Ok(marker)
}

pub(crate) fn parse_all<'a>(
  data: &'a [u8],
  segments: &mut Vec<Segment<'a>>,
) -> Result<(), DecodeError> {
  let Ok(mut reader) = Reader::new(data);
  let Ok(limit) = reader.remaining();

  for _segment in 0..limit {
    let Ok(remaining) = reader.remaining();

    match remaining {
      0 => break,
      _ => {}
    }

    let header = parse_header(&mut reader)?;
    let length = parse_segment(&reader, &header)?;
    let body = reader.bytes(length)?;
    let kind = header.kind;

    segments.push(Segment { header, data: body });

    match kind {
      Kind::EndOfFile => break,
      Kind::SymbolDictionary
      | Kind::TextRegion(_)
      | Kind::PatternDictionary
      | Kind::HalftoneRegion(_)
      | Kind::GenericRegion(_)
      | Kind::RefinementRegion(_)
      | Kind::PageInformation
      | Kind::EndOfPage
      | Kind::EndOfStripe
      | Kind::Profiles
      | Kind::Tables
      | Kind::ColourPalette
      | Kind::Extension => {}
    }
  }

  Ok(())
}

fn parse_segment(reader: &Reader<'_>, header: &Header) -> Result<u32, DecodeError> {
  Ok(match header.length {
    Length::Known(length) => length,
    Length::Unknown => unknown_length(reader)?,
  })
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Page {
  pub(crate) size: Size<u32>,
  pub(crate) default_pixel: Color,
}

pub(crate) fn parse_page(data: &[u8]) -> Result<Page, DecodeError> {
  let Ok(mut reader) = Reader::new(data);
  let width = reader.u32()?;
  let height = reader.u32()?;
  let _horizontal_resolution = reader.u32()?;
  let default_pixel = parse_default_pixel(&mut reader)?;

  Ok(Page {
    size: Size { width, height },
    default_pixel,
  })
}

fn parse_default_pixel(reader: &mut Reader<'_>) -> Result<Color, DecodeError> {
  let _vertical_resolution = reader.u32()?;
  let flags = reader.byte()?;
  let _striping = reader.u16()?;
  Ok(match flags.wrapping_shr(2) & 1 {
    0 => Color::White,
    _ => Color::Black,
  })
}
