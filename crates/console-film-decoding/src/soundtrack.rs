//! Supply audio from the same positioned source and sample tables as pictures.
//! Only the audio decoder interprets codec initialization records.

use console_core_audio_decoding::core::codecs::{CODEC_TYPE_NULL, CodecParameters};
use console_core_audio_decoding::core::errors::{Error, Result, end_of_stream_error};
use console_core_audio_decoding::core::formats::{Packet, Track};
use console_core_audio_decoding::core::units::{Time, TimeBase};
use console_core_audio_decoding::soundtrack::{
  AudioDescription, Cursor, Selection, Soundtrack, base_media_parameters, matroska_parameters,
};
use console_core_number_conversion::{fitted, index, toward_zero_u32};
use console_core_video_decoding::{base_media, matroska};

use crate::{Container, Film};

const INVALID_TRACK: Error = Error::DecodeError("invalid soundtrack track");
const INVALID_CLOCK: Error = Error::DecodeError("invalid soundtrack time base");

impl Soundtrack for Film {
  fn select(&self, from: Time) -> Result<Option<Selection>> {
    match &self.container {
      Container::Mpeg4(movie) => {
        for (number, track) in (0u32..).zip(&movie.tracks) {
          let description = match (track.kind, &track.audio_description) {
            (base_media::TrackKind::Audio, Some(description)) => description,
            (_, _) => continue,
          };
          let parameters = base_media_parameters(description)?;
          let base = TimeBase::new(1, track.timescale)?;
          let selected = select(number, parameters, base, from, |ticks| {
            track.sample_at_presentation_time(ticks)
          })?;
          match selected {
            Some(track) => return Ok(Some(track)),
            None => continue,
          }
        }
      }
      Container::Matroska(movie) => {
        for (number, track) in (0u32..).zip(&movie.tracks) {
          let selected = matroska_selection(number, track, from)?;
          match selected {
            Some(track) => return Ok(Some(track)),
            None => continue,
          }
        }
      }
    }
    Ok(None)
  }

  fn packet(&self, at: Cursor) -> Result<Packet> {
    let Ok(track) = index(at.track);
    let Ok(sample) = index(at.sample);
    let (bytes, pts, duration) = match &self.container {
      Container::Mpeg4(movie) => {
        let track = movie.tracks.get(track).ok_or(INVALID_TRACK)?;
        match track.kind {
          base_media::TrackKind::Audio => {}
          _ => return Err(INVALID_TRACK),
        }
        let Ok(stamp) = track.presentation_pts(at.sample);
        let (stored, pts) = match (track.samples.get(sample), stamp) {
          (Some(stored), Some(pts)) => (stored, pts),
          (_, _) => return end_of_stream_error(),
        };
        let bytes = track
          .read_sample(&self.opened, at.sample)
          .map_err(read_error)?;
        (bytes, pts, u64::from(stored.duration))
      }
      Container::Matroska(movie) => {
        let track = movie.tracks.get(track).ok_or(INVALID_TRACK)?;
        match track.kind {
          matroska::TrackKind::Audio => {}
          _ => return Err(INVALID_TRACK),
        }
        let stored = match track.samples.get(sample) {
          Some(stored) => stored,
          None => return end_of_stream_error(),
        };
        let bytes = movie
          .read_sample(&self.opened, u64::from(at.track), at.sample)
          .map_err(read_error)?;
        (bytes, stored.pts, stored.duration)
      }
    };
    let Ok(timestamp) = fitted::<i64, u64>(pts);
    let Ok(packet) =
      Packet::new_from_boxed_slice(at.track, timestamp, duration, bytes.into_boxed_slice());
    Ok(packet)
  }
}

fn read_error(error: impl std::error::Error + Send + Sync + 'static) -> Error {
  Error::IoError(std::io::Error::other(error))
}

fn matroska_selection(
  number: u32,
  track: &matroska::Track,
  from: Time,
) -> Result<Option<Selection>> {
  let audio = match (track.kind, &track.audio) {
    (matroska::TrackKind::Audio, Some(audio)) => audio,
    (_, _) => return Ok(None),
  };
  let Ok(rate_hz) = toward_zero_u32(audio.sampling_frequency.0.round());
  let parameters = matroska_parameters(AudioDescription {
    codec_id: &track.codec_id,
    private: &track.codec_private,
    rate_hz,
    channels: audio.channels,
    bit_depth: audio.bit_depth,
  })?;
  let (numerator, denominator) = track.timebase;
  let over = u32::try_from(numerator).map_err(|_| INVALID_CLOCK)?;
  let under = u32::try_from(denominator).map_err(|_| INVALID_CLOCK)?;
  let base = TimeBase::new(over, under)?;
  select(number, parameters, base, from, |ticks| {
    track.sample_at_pts(ticks)
  })
}

fn select(
  number: u32,
  mut parameters: CodecParameters,
  base: TimeBase,
  from: Time,
  sample_at: impl FnOnce(i64) -> std::result::Result<Option<u32>, console_core_never::Never>,
) -> Result<Option<Selection>> {
  match parameters.codec {
    CODEC_TYPE_NULL => return Ok(None),
    _ => {}
  }
  let Ok(ticks) = base.calc_timestamp(from);
  let Ok(at) = fitted::<u64, i64>(ticks);
  let Ok(first) = sample_at(at);
  let Ok(_configured) = parameters.with_time_base(base);
  let Ok(track) = Track::new(number, parameters);
  Ok(first.map(|sample| Selection {
    track,
    first_sample: match ticks {
      0 => 0,
      _ => sample,
    },
  }))
}
