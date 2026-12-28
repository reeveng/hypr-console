//! A track: the media header that says how its timestamps count, and the sample table.

use console_core_audio_decoding_interfaces::errors::{Error, Result, decode_error};
use console_core_byte_streams::ReadBytes;

use crate::atoms::sample_table::StblAtom;
use crate::atoms::{Atom, AtomHeader, AtomIterator, Kind, Required};

const MISSING_TKHD: Error = Error::DecodeError("isomp4: missing tkhd atom");

const MISSING_MDHD: Error = Error::DecodeError("isomp4: missing mdhd atom");

const MISSING_HDLR: Error = Error::DecodeError("isomp4: missing hdlr atom");

const MISSING_MINF: Error = Error::DecodeError("isomp4: missing minf atom");

const MISSING_STBL: Error = Error::DecodeError("isomp4: missing stbl atom");

const MISSING_MDIA: Error = Error::DecodeError("isomp4: missing mdia atom");

pub struct MdhdAtom {
  pub timescale: u32,
  pub duration: u64,
}

impl Atom for MdhdAtom {
  fn read<B: ReadBytes>(reader: &mut B, _header: AtomHeader) -> Result<Self> {
    let full_box = AtomHeader::read_full_box(reader)?;
    let (timescale, duration) = match full_box.version {
      0 => {
        let (timescale, duration) = Self::read_timescale(reader)?;
        (timescale, duration)
      }
      1 => {
        let (timescale, duration) = Self::read_for_timescale(reader)?;
        (timescale, duration)
      }
      _ => return decode_error("isomp4: invalid mdhd version"),
    };
    Self::read_duration(reader, timescale, duration)
  }
}

impl MdhdAtom {
  fn read_timescale<B: ReadBytes>(reader: &mut B) -> Result<(u32, u64)> {
    reader.ignore_bytes(8)?;
    let timescale = reader.read_be_u32()?;
    let parsed_duration = reader.read_be_u32()?;
    let duration = match parsed_duration {
      u32::MAX => u64::MAX,
      duration => u64::from(duration),
    };
    Ok((timescale, duration))
  }

  fn read_for_timescale<B: ReadBytes>(reader: &mut B) -> Result<(u32, u64)> {
    reader.ignore_bytes(16)?;
    let timescale = reader.read_be_u32()?;
    let duration = reader.read_be_u64()?;
    Ok((timescale, duration))
  }

  fn read_duration<B: ReadBytes>(reader: &mut B, timescale: u32, duration: u64) -> Result<Self> {
    reader.ignore_bytes(4)?;
    Ok(MdhdAtom {
      timescale,
      duration,
    })
  }
}

pub struct MinfAtom {
  pub stbl: StblAtom,
}

impl Atom for MinfAtom {
  fn read<B: ReadBytes>(reader: &mut B, header: AtomHeader) -> Result<Self> {
    let Ok(mut iter) = AtomIterator::new(reader, header);
    let mut stbl = None;
    let Ok(limit) = iter.atoms_at_most();

    for _ in 0..limit {
      let next = iter.next()?;

      match next {
        Some(AtomHeader {
          kind: Kind::SAMPLE_TABLE,
          ..
        }) => {
          let parsed_stbl = iter.read_atom::<StblAtom>()?;
          stbl = Some(parsed_stbl);
        }
        Some(_) => {}
        None => break,
      }
    }

    let parsed_stbl_2 = stbl.ok_or(MISSING_STBL)?;
    Ok(MinfAtom {
      stbl: parsed_stbl_2,
    })
  }
}

pub struct MdiaAtom {
  pub mdhd: MdhdAtom,
  pub minf: MinfAtom,
}

impl Atom for MdiaAtom {
  fn read<B: ReadBytes>(reader: &mut B, header: AtomHeader) -> Result<Self> {
    let Ok(mut iter) = AtomIterator::new(reader, header);
    let mut mdhd = None;
    let mut handler = Required::Absent;
    let mut minf = None;
    let Ok(limit) = iter.atoms_at_most();

    for _ in 0..limit {
      let next = iter.next()?;

      match next {
        Some(AtomHeader {
          kind: Kind::MEDIA_HEADER,
          ..
        }) => {
          let parsed_mdhd = iter.read_atom::<MdhdAtom>()?;
          mdhd = Some(parsed_mdhd);
        }
        Some(AtomHeader {
          kind: Kind::HANDLER,
          ..
        }) => handler = Required::Seen,
        Some(AtomHeader {
          kind: Kind::MEDIA_INFO,
          ..
        }) => {
          let parsed_minf = iter.read_atom::<MinfAtom>()?;
          minf = Some(parsed_minf);
        }
        Some(_) => {}
        None => break,
      }
    }

    let media_header = mdhd.ok_or(MISSING_MDHD)?;
    handler.checked(MISSING_HDLR)?;
    let media_info = minf.ok_or(MISSING_MINF)?;

    Ok(MdiaAtom {
      mdhd: media_header,
      minf: media_info,
    })
  }
}

pub struct TrakAtom {
  pub mdia: MdiaAtom,
}

impl Atom for TrakAtom {
  fn read<B: ReadBytes>(reader: &mut B, header: AtomHeader) -> Result<Self> {
    let Ok(mut iter) = AtomIterator::new(reader, header);
    let mut track_header = Required::Absent;
    let mut mdia = None;
    let Ok(limit) = iter.atoms_at_most();

    for _ in 0..limit {
      let next = iter.next()?;

      match next {
        Some(AtomHeader {
          kind: Kind::TRACK_HEADER,
          ..
        }) => track_header = Required::Seen,
        Some(AtomHeader {
          kind: Kind::MEDIA, ..
        }) => {
          let parsed_mdia = iter.read_atom::<MdiaAtom>()?;
          mdia = Some(parsed_mdia);
        }
        Some(_) => {}
        None => break,
      }
    }

    track_header.checked(MISSING_TKHD)?;
    let media = mdia.ok_or(MISSING_MDIA)?;

    Ok(TrakAtom { mdia: media })
  }
}
