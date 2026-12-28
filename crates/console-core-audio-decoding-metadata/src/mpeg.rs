//! MPEG duration comes from a declared frame count, or the bytes between matching headers.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use std::cmp::Ordering;
use std::io::{Read, Seek};

use console_core_audio_decoding_moving_picture_experts_group_audio_frames::{
  FrameTiming, frame_timing,
};

use crate::Contents;
use crate::bytes::Source;
use crate::fault::{Malformed, ParseError};

pub(crate) fn read<R: Read + Seek>(reader: &mut R) -> Result<Contents, ParseError> {
  let mut source = Source::new(reader)?;
  let mut id3 = crate::id3v2::leading(&mut source)?;
  let beginning = source.at()?;
  let Ok(length) = source.length();
  let id3v1 = crate::id3v1::trailer(&mut source, length)?;
  let Ok(audio_end) = read_audio_end(length, &id3v1);
  let ape = crate::ape::trailer(&mut source, audio_end)?;
  let Ok(audio_end_2) = read_for_audio_end(audio_end, &ape);
  let mut first = None;

  'headers: for offset in beginning..audio_end_2.within_limits_subtract(3) {
    source.seek_to(offset)?;

    let word = source.array::<4>()?;

    match (&id3, word) {
      (None, [b'I', b'D', b'3', _]) => {
        source.seek_to(offset)?;

        let value_1 = crate::id3v2::leading(&mut source)?;

        id3 = value_1;
      }
      (Some(_), _) | (None, _) => {}
    }

    let candidate = frame_timing(&word).map_err(|_invalid| Malformed::Frame)?;

    match candidate {
      Some(candidate_2) => {
        source.seek_to(offset)?;

        let frame = source.upto(u64::from(candidate_2.bytes))?;
        let timing = frame_timing(&frame).map_err(|_invalid| Malformed::Frame)?;

        first = timing.map(|timing_2| (offset, timing_2));

        break 'headers;
      }
      None => {}
    }
  }

  let (offset, first_2) = first.ok_or(Malformed::NoAudio)?;
  let duration = match first_2.declared_frames {
    Some(frames) => crate::duration::rounded(crate::duration::Interval {
      units: first_2.samples.within_limits_multiply(u64::from(frames)),
      per_second: u64::from(first_2.sample_rate),
    })
    .map_err(ParseError::from),
    None => estimated(&mut source, first_2, offset..audio_end_2),
  };
  let duration_2 = duration?;

  let mut tags = Vec::new();

  match id3 {
    Some(id3_2) => {
      let Ok(tag) = id3_2.tag();

      tags.push(tag);
    }
    None => {}
  }

  tags.extend(id3v1.map(|(tag, _start)| tag));
  tags.extend(ape.map(|(tag, _start)| tag));

  Ok(Contents {
    duration: duration_2,
    tags,
  })
}

fn read_audio_end(
  length: u64,
  id3v1: &Option<(crate::tag::Tag, u64)>,
) -> Result<u64, console_core_never::Never> {
  Ok(match id3v1 {
    Some((_tag, start)) => *start,
    None => length,
  })
}

fn read_for_audio_end(
  audio_end: u64,
  ape: &Option<(crate::tag::Tag, u64)>,
) -> Result<u64, console_core_never::Never> {
  Ok(match ape {
    Some((_tag, start)) => *start,
    None => audio_end,
  })
}

fn estimated<R: Read + Seek>(
  source: &mut Source<'_, R>,
  first: FrameTiming,
  range: std::ops::Range<u64>,
) -> Result<console_core_time::Duration, ParseError> {
  let mut end = range.start.within_limits_add(u64::from(first.bytes));

  'headers: for offset in (range.start..range.end.within_limits_subtract(3)).rev() {
    let candidate = estimated_for_offset(source, offset)?;

    match candidate {
      Some(candidate_2) => match candidate_2.stream.cmp(&first.stream) {
        Ordering::Equal => {
          end = offset.within_limits_add(u64::from(candidate_2.bytes));

          break 'headers;
        }
        Ordering::Less | Ordering::Greater => {}
      },
      None => {}
    }
  }

  let bytes = end.within_limits_subtract(range.start);
  let bits = bytes.within_limits_multiply(8);
  estimated_with_bits(first, bits)
}

fn estimated_with_bits(
  first: FrameTiming,
  bits: u64,
) -> Result<console_core_time::Duration, ParseError> {
  let rate = u64::from(first.bitrate).wrapping_div(1000);
  let milliseconds = bits
    .within_limits_add(rate.wrapping_div(2))
    .checked_div(rate)
    .ok_or(Malformed::Properties)?;

  Ok(console_core_time::Duration::from_millis(milliseconds))
}

fn estimated_for_offset<R: Read + Seek>(
  source: &mut Source<'_, R>,
  offset: u64,
) -> Result<Option<FrameTiming>, ParseError> {
  source.seek_to(offset)?;

  let word = source.array::<4>()?;
  let candidate = frame_timing(&word).map_err(|_invalid| Malformed::Frame)?;
  Ok(candidate)
}
