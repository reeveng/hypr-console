//! The average ADTS frame bitrate determines the length of a raw AAC stream.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use console_core_time::Duration;
use std::cmp::Ordering;
use std::io::{Read, Seek};

use console_core_audio_decoding_advanced_audio_coding::adts_frame;

use crate::Contents;
use crate::bytes::Source;
use crate::fault::{Malformed, ParseError};

pub(crate) fn read<R: Read + Seek>(reader: &mut R) -> Result<Contents, ParseError> {
  let mut source = Source::new(reader)?;
  let id3 = crate::id3v2::leading(&mut source)?;
  let beginning = source.at()?;
  let Ok(length) = source.length();
  let id3v1 = crate::id3v1::trailer(&mut source, length)?;
  let Ok(end) = read_id3v(length, &id3v1);
  let mut offset = beginning;
  let mut rates = 0u64;
  let mut frames = 0u64;

  'frames: for _frame in 0..end {
    match offset.within_limits_add(7).cmp(&end) {
      Ordering::Greater => break 'frames,
      Ordering::Less | Ordering::Equal => {}
    }

    let parsed = read_frame(&mut source, offset)?;

    match parsed {
      Some(frame) => {
        let next = offset.within_limits_add(u64::from(frame.bytes));

        match next.within_limits_add(7).cmp(&end) {
          Ordering::Greater => break 'frames,
          Ordering::Less | Ordering::Equal => {}
        }

        let following = read_on_frame(&mut source, next)?;

        match following.reject(|candidate| candidate.stream != frame.stream) {
          None => {
            offset = offset.within_limits_add(1);

            continue 'frames;
          }
          Some(_same_stream) => {}
        }

        let bits_per_second = u64::from(frame.bytes)
          .within_limits_multiply(u64::from(frame.sample_rate))
          .wrapping_div(1024)
          .within_limits_multiply(8);

        rates = rates.within_limits_add(bits_per_second.wrapping_div(1024));
        frames = frames.within_limits_add(1);
        offset = next;
      }
      None => offset = offset.within_limits_add(1),
    }
  }

  let rate = rates.checked_div(frames).ok_or(Malformed::NoAudio)?;
  let Ok(stripped) = read_stripped(&id3, beginning);
  let stream_length = end.within_limits_subtract(stripped);
  let milliseconds = stream_length
    .within_limits_multiply(8)
    .checked_div(rate)
    .ok_or(Malformed::Properties)?;
  let Ok(mut tags) = read_tags(id3);

  tags.extend(id3v1.map(|(tag, _start)| tag));

  Ok(Contents {
    duration: Duration::from_millis(milliseconds),
    tags,
  })
}

fn read_id3v(
  length: u64,
  id3v1: &Option<(crate::tag::Tag, u64)>,
) -> Result<u64, console_core_never::Never> {
  Ok(match id3v1 {
    Some((_tag, start)) => *start,
    None => length,
  })
}

fn read_frame<R: Read + Seek>(
  source: &mut Source<'_, R>,
  offset: u64,
) -> Result<Option<console_core_audio_decoding_advanced_audio_coding::AdtsFrame>, ParseError> {
  source.seek_to(offset)?;

  let header = source.array::<7>()?;
  let parsed = adts_frame(header).map_err(|_invalid| Malformed::Frame)?;
  Ok(parsed)
}

fn read_on_frame<R: Read + Seek>(
  source: &mut Source<'_, R>,
  next: u64,
) -> Result<Option<console_core_audio_decoding_advanced_audio_coding::AdtsFrame>, ParseError> {
  source.seek_to(next)?;

  let next_header = source.array::<7>()?;
  let following = adts_frame(next_header).map_err(|_invalid| Malformed::Frame)?;
  Ok(following)
}

fn read_stripped(
  id3: &Option<crate::id3v2::Id3v2>,
  beginning: u64,
) -> Result<u64, console_core_never::Never> {
  Ok(match id3 {
    Some(_tag) => beginning.within_limits_subtract(10),
    None => 0,
  })
}

fn read_tags(
  id3: Option<crate::id3v2::Id3v2>,
) -> Result<Vec<crate::tag::Tag>, console_core_never::Never> {
  let mut tags = Vec::new();

  match id3 {
    Some(id3_2) => {
      let Ok(tag) = id3_2.tag();

      tags.push(tag);
    }
    None => {}
  }

  Ok(tags)
}
