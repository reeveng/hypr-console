//! A movie fragment: the header that numbers it, and the track fragments whose runs say how long
//! and how big each sample is.

use console_core_audio_decoding_interfaces::errors::{Error, Result};
use console_core_byte_streams::ReadBytes;
use console_core_number_conversion::index;

use crate::atoms::{Atom, AtomHeader, AtomIterator, Kind, OVERFLOW};

const MISSING_MFHD: Error = Error::DecodeError("isomp4: missing mfhd atom");

const MISSING_TFHD: Error = Error::DecodeError("isomp4: missing tfhd atom");

const NO_SAMPLE: Error = Error::DecodeError("isomp4: invalid sample index");

const FIRST_SAMPLE_UNSAID: Error =
  Error::DecodeError("isomp4: first sample flagged for a field the run does not carry");

const FLAGS_CONFLICT: Error =
  Error::DecodeError("isomp4: sample-flag-present and first-sample-flags-present flags are set");

const DATA_OFFSET_PRESENT: u32 = 0x1;
const FIRST_SAMPLE_FLAGS_PRESENT: u32 = 0x4;
const SAMPLE_DURATION_PRESENT: u32 = 0x100;
const SAMPLE_SIZE_PRESENT: u32 = 0x200;
const SAMPLE_FLAGS_PRESENT: u32 = 0x400;
const SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT: u32 = 0x800;

#[derive(Clone, Copy)]
struct FieldMask(u32);

#[derive(Clone, Copy)]
pub struct DefaultDuration(pub u32);

#[derive(Clone, Copy)]
pub struct DefaultSize(pub u32);

fn optional_u32<B: ReadBytes>(
  reader: &mut B,
  flags: u32,
  mask: FieldMask,
) -> Result<Option<u32>> {
  match flags & mask.0 {
    0 => Ok(None),
    _ => {
      let value = reader.read_be_u32()?;

      Ok(Some(value))
    }
  }
}

fn skipped<B: ReadBytes>(reader: &mut B, flags: u32, mask: FieldMask) -> Result<()> {
  match flags & mask.0 {
    0 => Ok(()),
    _ => {
      reader.ignore_bytes(4)?;

      Ok(())
    }
  }
}

fn total(values: &[u32]) -> Result<u64> {
  values
    .iter()
    .try_fold(0u64, |held, value| held.checked_add(u64::from(*value)))
    .ok_or(OVERFLOW)
}

enum Samples {
  Inherited,
  Listed { entries: Vec<u32>, total: u64 },
}

struct DefaultValue(u32);

impl Samples {
  fn listed(entries: Vec<u32>) -> Result<Self> {
    let sum = total(&entries)?;

    Ok(Self::Listed {
      entries,
      total: sum,
    })
  }

  fn total(&self, count: u32, default: DefaultValue) -> Result<u64> {
    match self {
      Self::Listed { total, .. } => Ok(*total),
      Self::Inherited => u64::from(count)
        .checked_mul(u64::from(default.0))
        .ok_or(OVERFLOW),
    }
  }

  fn running(&self, sample_num_rel: u32, default: DefaultValue) -> Result<(u64, u32)> {
    match self {
      Self::Listed { entries, .. } => {
        let Ok(at) = index(sample_num_rel);
        let before = entries.get(..at).ok_or(NO_SAMPLE)?;
        let value = entries.get(at).ok_or(NO_SAMPLE)?;
        Self::running_for_listed(before, value)
      }
      Self::Inherited => {
        let preceding = u64::from(sample_num_rel)
          .checked_mul(u64::from(default.0))
          .ok_or(OVERFLOW)?;

        Ok((preceding, default.0))
      }
    }
  }

  fn running_for_listed(before: &[u32], value: &u32) -> Result<(u64, u32)> {
    let preceding = total(before)?;

    Ok((preceding, *value))
  }
}

pub struct TfhdAtom {
  pub track_id: u32,
  pub base_data_offset: Option<u64>,
  pub default_sample_duration: Option<u32>,
  pub default_sample_size: Option<u32>,
}

impl Atom for TfhdAtom {
  fn read<B: ReadBytes>(reader: &mut B, _header: AtomHeader) -> Result<Self> {
    let parsed_flags = AtomHeader::read_full_box(reader)?;
    let flags = parsed_flags.flags;
    let (track_id, base_data_offset) = Self::read_track_id(reader, flags)?;
    let default_sample_duration = optional_u32(reader, flags, FieldMask(0x8))?;
    let default_sample_size = optional_u32(reader, flags, FieldMask(0x10))?;
    skipped(reader, flags, FieldMask(0x20))?;
    Ok(TfhdAtom {
      track_id,
      base_data_offset,
      default_sample_duration,
      default_sample_size,
    })
  }
}

impl TfhdAtom {
  fn read_track_id<B: ReadBytes>(reader: &mut B, flags: u32) -> Result<(u32, Option<u64>)> {
    let track_id = reader.read_be_u32()?;
    let base_data_offset = match flags & 0x1 {
      0 => None,
      _ => {
        let offset = reader.read_be_u64()?;
        Some(offset)
      }
    };
    skipped(reader, flags, FieldMask(0x2))?;
    Ok((track_id, base_data_offset))
  }
}

pub struct TrunAtom {
  pub data_offset: Option<i32>,
  pub sample_count: u32,
  durations: Samples,
  sizes: Samples,
}

impl TrunAtom {
  pub fn total_duration(&self, default_dur: DefaultDuration) -> Result<u64> {
    self
      .durations
      .total(self.sample_count, DefaultValue(default_dur.0))
  }

  pub fn total_size(&self, default_size: DefaultSize) -> Result<u64> {
    self
      .sizes
      .total(self.sample_count, DefaultValue(default_size.0))
  }

  pub fn sample_timing(
    &self,
    sample_num_rel: u32,
    default_dur: DefaultDuration,
  ) -> Result<(u64, u32)> {
    self
      .durations
      .running(sample_num_rel, DefaultValue(default_dur.0))
  }

  pub fn sample_size(&self, sample_num_rel: u32, default_size: DefaultSize) -> Result<u32> {
    match &self.sizes {
      Samples::Listed { entries, .. } => {
        let Ok(at) = index(sample_num_rel);

        entries.get(at).copied().ok_or(NO_SAMPLE)
      }
      Samples::Inherited => Ok(default_size.0),
    }
  }

  pub fn sample_offset(
    &self,
    sample_num_rel: u32,
    default_size: DefaultSize,
  ) -> Result<(u64, u32)> {
    self
      .sizes
      .running(sample_num_rel, DefaultValue(default_size.0))
  }

  pub fn ts_sample(&self, ts_rel: u64, default_dur: DefaultDuration) -> Result<u32> {
    match &self.durations {
      Samples::Listed { entries, .. } => Self::ts_sample_for_listed(ts_rel, entries),
      Samples::Inherited => match ts_rel.checked_div(u64::from(default_dur.0)) {
        Some(samples) => u32::try_from(samples).map_err(|_too_many| OVERFLOW),
        None => Ok(0),
      },
    }
  }

  fn ts_sample_for_listed(ts_rel: u64, entries: &[u32]) -> Result<u32> {
    let mut ts_delta = ts_rel;
    let mut sample_num: u32 = 0;

    for dur in entries {
      match ts_delta.checked_sub(u64::from(*dur)) {
        Some(rest) => {
          ts_delta = rest;
          let parsed_sample_num = sample_num.checked_add(1).ok_or(OVERFLOW)?;
          sample_num = parsed_sample_num;
        }
        None => break,
      }
    }

    Ok(sample_num)
  }
}

impl Atom for TrunAtom {
  fn read<B: ReadBytes>(reader: &mut B, _header: AtomHeader) -> Result<Self> {
    let parsed_flags = AtomHeader::read_full_box(reader)?;
    let flags = parsed_flags.flags;
    let sample_count = reader.read_be_u32()?;
    let data_offset = Self::read_data_offset(reader, flags)?;
    let first_sample_flags = Self::read_first_sample_flags(reader, flags)?;

    let mut duration_values = Vec::new();
    let mut size_values = Vec::new();

    let listed_count = match flags
      & (SAMPLE_DURATION_PRESENT
        | SAMPLE_SIZE_PRESENT
        | SAMPLE_FLAGS_PRESENT
        | SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT)
    {
      0 => 0,
      _ => sample_count,
    };

    for _ in 0..listed_count {
      Self::read_for_flags(reader, flags, &mut duration_values)?;

      Self::read_flags(reader, flags, &mut size_values)?;
    }

    let Ok(first_flagged) = Self::read_first_flagged(first_sample_flags);
    let durations = match flags & SAMPLE_DURATION_PRESENT {
      0 => match (sample_count, first_flagged & FIRST_SAMPLE_FLAGS_PRESENT) {
        (0, _) | (_, 0) => Samples::Inherited,
        _ => return Err(FIRST_SAMPLE_UNSAID),
      },
      _ => Samples::listed(duration_values)?,
    };
    let sizes = match flags & SAMPLE_SIZE_PRESENT {
      0 => match (sample_count, first_flagged & SAMPLE_SIZE_PRESENT) {
        (0, _) | (_, 0) => Samples::Inherited,
        _ => return Err(FIRST_SAMPLE_UNSAID),
      },
      _ => Samples::listed(size_values)?,
    };

    Ok(TrunAtom {
      data_offset,
      sample_count,
      durations,
      sizes,
    })
  }
}

impl TrunAtom {
  fn read_data_offset<B: ReadBytes>(reader: &mut B, flags: u32) -> Result<Option<i32>> {
    Ok(match flags & DATA_OFFSET_PRESENT {
      0 => None,
      _ => {
        let offset = reader.read_be_i32()?;
        Some(offset)
      }
    })
  }

  fn read_first_sample_flags<B: ReadBytes>(reader: &mut B, flags: u32) -> Result<Option<u32>> {
    let first_sample_flags = optional_u32(reader, flags, FieldMask(FIRST_SAMPLE_FLAGS_PRESENT))?;

    match (first_sample_flags, flags & SAMPLE_FLAGS_PRESENT) {
      (Some(_), 0) | (None, _) => {}
      (Some(_), _) => return Err(FLAGS_CONFLICT),
    }

    Ok(first_sample_flags)
  }

  fn read_for_flags<B: ReadBytes>(
    reader: &mut B,
    flags: u32,
    duration_values: &mut Vec<u32>,
  ) -> Result<()> {
    match flags & SAMPLE_DURATION_PRESENT {
      0 => {}
      _ => {
        let parsed_value = reader.read_be_u32()?;
        duration_values.push(parsed_value)
      }
    }

    Ok(())
  }

  fn read_flags<B: ReadBytes>(
    reader: &mut B,
    flags: u32,
    size_values: &mut Vec<u32>,
  ) -> Result<()> {
    match flags & SAMPLE_SIZE_PRESENT {
      0 => {}
      _ => {
        let parsed_value_2 = reader.read_be_u32()?;
        size_values.push(parsed_value_2)
      }
    }

    skipped(reader, flags, FieldMask(SAMPLE_FLAGS_PRESENT))?;
    skipped(
      reader,
      flags,
      FieldMask(SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT),
    )?;
    Ok(())
  }

  fn read_first_flagged(
    first_sample_flags: Option<u32>,
  ) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match first_sample_flags {
      Some(first) => first,
      None => 0,
    })
  }
}

pub struct TrafAtom {
  pub tfhd: TfhdAtom,
  pub truns: Vec<TrunAtom>,
  pub total_sample_count: u32,
}

impl Atom for TrafAtom {
  fn read<B: ReadBytes>(reader: &mut B, header: AtomHeader) -> Result<Self> {
    let mut tfhd = None;
    let mut truns = Vec::new();
    let Ok(mut iter) = AtomIterator::new(reader, header);
    let mut total_sample_count: u32 = 0;
    let Ok(limit) = iter.atoms_at_most();

    for _ in 0..limit {
      let next = iter.next()?;

      match next {
        Some(AtomHeader {
          kind: Kind::TRACK_FRAGMENT_HEADER,
          ..
        }) => {
          let parsed_tfhd = iter.read_atom::<TfhdAtom>()?;
          tfhd = Some(parsed_tfhd);
        }
        Some(AtomHeader {
          kind: Kind::TRACK_FRAGMENT_RUN,
          ..
        }) => {
          let trun = iter.read_atom::<TrunAtom>()?;
          let parsed_total_sample_count = total_sample_count
            .checked_add(trun.sample_count)
            .ok_or(OVERFLOW)?;
          total_sample_count = parsed_total_sample_count;
          truns.push(trun);
        }
        Some(_) => {}
        None => break,
      }
    }

    let parsed_tfhd_2 = tfhd.ok_or(MISSING_TFHD)?;
    Ok(TrafAtom {
      tfhd: parsed_tfhd_2,
      truns,
      total_sample_count,
    })
  }
}

pub struct MoofAtom {
  pub moof_base_pos: u64,
  pub trafs: Vec<TrafAtom>,
}

impl Atom for MoofAtom {
  fn read<B: ReadBytes>(reader: &mut B, header: AtomHeader) -> Result<Self> {
    let moof_base_pos = reader
      .pos()
      .checked_sub(header.header_len)
      .ok_or(OVERFLOW)?;
    let mut sequence_number = None;
    let mut trafs = Vec::new();
    let Ok(mut iter) = AtomIterator::new(reader, header);
    let Ok(limit) = iter.atoms_at_most();

    for _ in 0..limit {
      let next = iter.next()?;

      match next {
        Some(AtomHeader {
          kind: Kind::MOVIE_FRAGMENT_HEADER,
          ..
        }) => {
          let parsed_sequence_number = iter.read_atom::<MfhdAtom>()?;
          sequence_number = Some(parsed_sequence_number.sequence_number);
        }
        Some(AtomHeader {
          kind: Kind::TRACK_FRAGMENT,
          ..
        }) => {
          let parsed_value = iter.read_atom::<TrafAtom>()?;
          trafs.push(parsed_value);
        }
        Some(_) => {}
        None => break,
      }
    }

    match sequence_number {
      Some(_sequence_number) => Ok(MoofAtom {
        moof_base_pos,
        trafs,
      }),
      None => Err(MISSING_MFHD),
    }
  }
}

struct MfhdAtom {
  sequence_number: u32,
}

impl Atom for MfhdAtom {
  fn read<B: ReadBytes>(reader: &mut B, _header: AtomHeader) -> Result<Self> {
    AtomHeader::read_full_box(reader)?;

    let sequence_number = reader.read_be_u32()?;

    Ok(MfhdAtom { sequence_number })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_byte_streams::BufReader;

  #[test]
  fn a_run_can_list_durations_and_inherit_sample_sizes() -> Result<()> {
    let mut bytes = 24_u32.to_be_bytes().to_vec();
    bytes.extend(b"trun");
    bytes.extend(SAMPLE_DURATION_PRESENT.to_be_bytes());
    bytes.extend(2_u32.to_be_bytes());
    bytes.extend(100_u32.to_be_bytes());
    bytes.extend(120_u32.to_be_bytes());
    let run = check_reader(&bytes)?;

    let duration = run.total_duration(DefaultDuration(80))?;
    let timing = run.sample_timing(1, DefaultDuration(80))?;
    let size = run.total_size(DefaultSize(30))?;
    let offset = run.sample_offset(1, DefaultSize(30))?;

    assert_eq!(duration, 220);
    assert_eq!(timing, (100, 120));
    assert_eq!(size, 60);
    assert_eq!(offset, (30, 30));
    Ok(())
  }

  #[cfg(test)]
  fn check_reader(bytes: &[u8]) -> Result<TrunAtom> {
    let Ok(mut reader) = BufReader::new(bytes);
    let header = AtomHeader::read(&mut reader)?;
    TrunAtom::read(&mut reader, header)
  }
}
