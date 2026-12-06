//! What a film's container says: where each picture is and when it is shown.
//!
//! The first bytes say which of the two containers a file is: an MPEG-4 or
//! QuickTime file opens with a box whose name is four letters at the fifth
//! byte, and a Matroska or WebM file with the EBML mark. Either is read into
//! the same few things -- the pictures in the order they are decoded, the
//! moment each is shown, which of them a decoder can start at, how the picture
//! is turned to be seen upright, and whether there is sound or anything to
//! read -- so nothing after this asks which container it was.
//!
//! A moment is kept in the container's own ticks and made into seconds once,
//! by the one number each container gives for the length of a tick, so an
//! MPEG-4 edit list and a Matroska timestamp scale are each applied in the
//! place that understands them.

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, toward_zero_i64};
use console_core_subtitle_files::{Cue, Seconds, Written};
use console_core_video_decoding::Codec;

use crate::{FramesPerSecond, Sound};
use console_core_byte_sources::{ByteSource, FileSource, SourceErrorKind};

const EBML: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];

const BOXES: [&[u8; 4]; 6] = [b"ftyp", b"moov", b"mdat", b"free", b"wide", b"skip"];

const ORDINARY_RATE: f64 = 30.0;

const NANOSECONDS: f64 = 1_000_000_000.0;

const A_LINE_WITH_NO_END: f64 = 4.0;

#[derive(Debug)]
pub enum ContainerFault {
  Unread(std::io::Error),
  Mpeg4(console_core_video_decoding_base_media_container::Error),
  Matroska(console_core_video_decoding_matroska_container::Error),
}

impl std::fmt::Display for ContainerFault {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ContainerFault::Unread(fault) => write!(to, "it would not read: {fault}"),
      ContainerFault::Mpeg4(fault) => {
        write!(to, "its MPEG-4 boxes are not what they should be: {fault}")
      }
      ContainerFault::Matroska(fault) => write!(
        to,
        "its Matroska elements are not what they should be: {fault}"
      ),
    }
  }
}

impl std::error::Error for ContainerFault {}

pub(crate) enum Container {
  Mpeg4(console_core_video_decoding_base_media_container::Mp4File),
  Matroska(Box<console_core_video_decoding_matroska_container::MkvFile>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
  pub(crate) pts: i64,
  pub(crate) key: Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
  Upright,
  Quarter,
  Half,
  ThreeQuarters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitles {
  pub track: u32,
  pub language: Language,
  pub name: String,
  pub written: Written,
}

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner fraction is seconds per timestamp tick"
  )
)]
pub(crate) struct SecondsPerTick(f64);

pub(crate) struct Video {
  pub(crate) track: u32,
  pub(crate) codec: Codec,
  pub(crate) samples: Vec<Sample>,
  pub(crate) a_tick: SecondsPerTick,
  pub(crate) rate: FramesPerSecond,
  pub(crate) shown: Size<u32>,
  pub(crate) turn: Turn,
}

pub(crate) struct Read {
  pub(crate) container: Container,
  pub(crate) video: Option<Video>,
  pub(crate) sound: Sound,
  pub(crate) subtitles: Vec<Subtitles>,
  pub(crate) seconds: Seconds,
}

pub(crate) fn read(opened: &FileSource) -> Result<Option<Read>, ContainerFault> {
  let mut head = [0u8; 8];

  let begun = ByteSource::read_at(opened, 0, &mut head);

  match begun {
    Ok(()) => {}
    Err(fault) => {
      return match ::core::primitive::bool::then_some(
        fault.kind() == SourceErrorKind::UnexpectedEof,
        (),
      ) {
        ::core::option::Option::Some(()) => Ok(None),
        ::core::option::Option::None => Err(ContainerFault::Unread(std::io::Error::from(fault))),
      };
    }
  }

  let [first, second, third, fourth, fifth, sixth, seventh, eighth] = head;

  match ::core::primitive::bool::then_some([first, second, third, fourth] == EBML, ()) {
    ::core::option::Option::Some(()) => {
      let file = console_core_video_decoding_matroska_container::open(opened)
        .map_err(ContainerFault::Matroska)?;

      let read = from_matroska(file)?;

      return Ok(Some(read));
    }
    ::core::option::Option::None => {}
  }

  let named = [fifth, sixth, seventh, eighth];

  match ::core::primitive::bool::then_some(BOXES.contains(&&named), ()) {
    ::core::option::Option::Some(()) => {
      let file = console_core_video_decoding_base_media_container::open(opened)
        .map_err(ContainerFault::Mpeg4)?;

      let read = from_mpeg4(file)?;

      Ok(Some(read))
    }
    ::core::option::Option::None => Ok(None),
  }
}

fn turned(quarters: Option<u8>) -> Result<Turn, Never> {
  Ok(match quarters {
    Some(1) => Turn::Quarter,
    Some(2) => Turn::Half,
    Some(3) => Turn::ThreeQuarters,
    Some(_) | None => Turn::Upright,
  })
}

fn shown(stored: Size<u32>, turn: Turn) -> Result<Size<u32>, Never> {
  Ok(match turn {
    Turn::Upright | Turn::Half => stored,
    Turn::Quarter | Turn::ThreeQuarters => Size {
      width: stored.height,
      height: stored.width,
    },
  })
}

fn rate_of(samples: &[Sample], a_tick: SecondsPerTick) -> Result<FramesPerSecond, Never> {
  let first = samples.iter().map(|sample| sample.pts).min();
  let last = samples.iter().map(|sample| sample.pts).max();
  let Ok(between) = fitted::<_, u64>(samples.len().saturating_sub(1));
  let Ok(between_2) = between.float();

  Ok(FramesPerSecond(match (first, last) {
    (Some(first_2), Some(last_2)) => {
      let Ok(ticks) = last_2.saturating_sub(first_2).float();
      let seconds = ticks * a_tick.0;

      match ::core::primitive::bool::then_some(seconds > 0.0 && between_2 > 0.0, ()) {
        ::core::option::Option::Some(()) => between_2 / seconds,
        ::core::option::Option::None => ORDINARY_RATE,
      }
    }
    (_, _) => ORDINARY_RATE,
  }))
}

fn mpeg4_codec(
  track: &console_core_video_decoding_base_media_container::Track,
) -> Result<Option<Codec>, Never> {
  let Ok(configured) = track.codec();

  Ok(match configured {
    Some(console_core_video_decoding_base_media_container::CodecConfig::Avc(config)) => {
      let Ok(record) = config.to_bytes();

      Some(Codec::Avc(record))
    }
    Some(console_core_video_decoding_base_media_container::CodecConfig::Hevc(config)) => {
      let Ok(record) = config.to_bytes();

      Some(Codec::Hevc(record))
    }
    Some(console_core_video_decoding_base_media_container::CodecConfig::Vp9(_)) => {
      Some(Codec::Vp9)
    }
    Some(console_core_video_decoding_base_media_container::CodecConfig::Av1(_)) => {
      Some(Codec::Av1)
    }
    Some(
      console_core_video_decoding_base_media_container::CodecConfig::ProRes { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Jpeg { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Dnx { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Apv(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Aac(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Mp3
      | console_core_video_decoding_base_media_container::CodecConfig::Pcm(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Alac { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Opus(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Flac(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Ac3 { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Eac3 { .. }
      | console_core_video_decoding_base_media_container::CodecConfig::Timecode(_)
      | console_core_video_decoding_base_media_container::CodecConfig::Unknown { .. },
    )
    | None => None,
  })
}

fn mpeg4_video(
  file: &console_core_video_decoding_base_media_container::Mp4File,
) -> Result<Option<Video>, Never> {
  let found = file.tracks.iter().zip(0u32..).find_map(|(track, number)| {
    match (track.kind, mpeg4_codec(track)) {
      (console_core_video_decoding_base_media_container::TrackKind::Video, Ok(Some(codec))) => {
        Some((track, number, codec))
      }
      (_, _) => None,
    }
  });

  let (track, number, codec) = match found {
    Some(found_2) => found_2,
    None => return Ok(None),
  };

  let samples: Vec<Sample> = track
    .samples
    .iter()
    .map(|sample| Sample {
      pts: sample.pts.saturating_add(track.edit_offset),
      key: match ::core::primitive::bool::then_some(sample.is_sync, ()) {
        ::core::option::Option::Some(()) => Key::Yes,
        ::core::option::Option::None => Key::No,
      },
    })
    .collect();

  let a_tick = SecondsPerTick(1.0 / f64::from(track.timescale.max(1)));
  let Ok(rate) = rate_of(&samples, a_tick);
  let Ok(quarters) = track.display_rotation();
  let Ok(turn) = turned(quarters);
  let Ok(picture) = track.video();

  let stored = match (track.width, track.height, picture) {
    (0, _, Some(video)) | (_, 0, Some(video)) => Size {
      width: u32::from(video.width),
      height: u32::from(video.height),
    },
    (width, height, _) => Size { width, height },
  };

  let Ok(shown) = shown(stored, turn);

  Ok(Some(Video {
    track: number,
    codec,
    samples,
    a_tick,
    rate,
    shown,
    turn,
  }))
}

fn from_mpeg4(
  file: console_core_video_decoding_base_media_container::Mp4File,
) -> Result<Read, ContainerFault> {
  let Ok(video) = mpeg4_video(&file);
  let audible = file.tracks.iter().any(|track| {
    track.kind == console_core_video_decoding_base_media_container::TrackKind::Audio
  });
  let Ok(length) = file.duration.float();
  let seconds = length / f64::from(file.timescale.max(1));

  Ok(Read {
    container: Container::Mpeg4(file),
    video,
    sound: match ::core::primitive::bool::then_some(audible, ()) {
      ::core::option::Option::Some(()) => Sound::Audible,
      ::core::option::Option::None => Sound::Silent,
    },
    subtitles: Vec::new(),
    seconds: Seconds(seconds),
  })
}

fn matroska_codec(
  track: &console_core_video_decoding_matroska_container::Track,
) -> Result<Option<Codec>, Never> {
  Ok(match &track.codec {
    console_core_video_decoding_matroska_container::Codec::Avc { avcc } => {
      Some(Codec::Avc(avcc.clone()))
    }
    console_core_video_decoding_matroska_container::Codec::Hevc { hvcc } => {
      Some(Codec::Hevc(hvcc.clone()))
    }
    console_core_video_decoding_matroska_container::Codec::Vp9 { .. } => Some(Codec::Vp9),
    console_core_video_decoding_matroska_container::Codec::Av1 { .. } => Some(Codec::Av1),
    console_core_video_decoding_matroska_container::Codec::Vp8
    | console_core_video_decoding_matroska_container::Codec::Apv { .. }
    | console_core_video_decoding_matroska_container::Codec::ProRes { .. }
    | console_core_video_decoding_matroska_container::Codec::Mjpeg
    | console_core_video_decoding_matroska_container::Codec::VfwFourcc { .. }
    | console_core_video_decoding_matroska_container::Codec::Aac { .. }
    | console_core_video_decoding_matroska_container::Codec::Opus { .. }
    | console_core_video_decoding_matroska_container::Codec::Vorbis { .. }
    | console_core_video_decoding_matroska_container::Codec::Flac { .. }
    | console_core_video_decoding_matroska_container::Codec::Pcm { .. }
    | console_core_video_decoding_matroska_container::Codec::Ac3
    | console_core_video_decoding_matroska_container::Codec::Eac3
    | console_core_video_decoding_matroska_container::Codec::Mp3
    | console_core_video_decoding_matroska_container::Codec::Mp2
    | console_core_video_decoding_matroska_container::Codec::SubRip
    | console_core_video_decoding_matroska_container::Codec::WebVtt
    | console_core_video_decoding_matroska_container::Codec::Ass { .. }
    | console_core_video_decoding_matroska_container::Codec::Other(_) => None,
  })
}

fn a_tick(
  track: &console_core_video_decoding_matroska_container::Track,
) -> Result<SecondsPerTick, Never> {
  let (over, under) = track.timebase;
  let Ok(over_2) = over.float();
  let Ok(under_2) = under.float();

  Ok(SecondsPerTick(
    match ::core::primitive::bool::then_some(under_2 > 0.0, ()) {
      ::core::option::Option::Some(()) => over_2 / under_2,
      ::core::option::Option::None => 0.001,
    },
  ))
}

fn matroska_video(
  file: &console_core_video_decoding_matroska_container::MkvFile,
) -> Result<Option<Video>, Never> {
  let found = file.tracks.iter().zip(0u32..).find_map(|(track, number)| {
    match (track.kind, matroska_codec(track)) {
      (console_core_video_decoding_matroska_container::TrackKind::Video, Ok(Some(codec))) => {
        Some((track, number, codec))
      }
      (_, _) => None,
    }
  });

  let (track, number, codec) = match found {
    Some(found_2) => found_2,
    None => return Ok(None),
  };

  let samples: Vec<Sample> = track
    .samples
    .iter()
    .map(|sample| Sample {
      pts: sample.pts,
      key: match ::core::primitive::bool::then_some(sample.keyframe, ()) {
        ::core::option::Option::Some(()) => Key::Yes,
        ::core::option::Option::None => Key::No,
      },
    })
    .collect();

  let Ok(a_tick) = a_tick(track);

  let rate = match track.default_duration_ns {
    Some(nanoseconds) => {
      let Ok(nanoseconds_2) = nanoseconds.float();

      FramesPerSecond(NANOSECONDS / nanoseconds_2.max(1.0))
    }
    None => {
      let Ok(rate) = rate_of(&samples, a_tick);

      rate
    }
  };

  let (stored, quarters) = match &track.video {
    Some(video) => {
      let (top, bottom, left, right) = video.crop;
      let width = video.pixel_width.saturating_sub(left.saturating_add(right));
      let height = video
        .pixel_height
        .saturating_sub(top.saturating_add(bottom));
      let Ok(quarters) = video.display_rotation();

      (Size { width, height }, quarters)
    }
    None => (
      Size {
        width: 0,
        height: 0,
      },
      None,
    ),
  };

  let Ok(turn) = turned(quarters);
  let Ok(shown) = shown(stored, turn);

  Ok(Some(Video {
    track: number,
    codec,
    samples,
    a_tick,
    rate,
    shown,
    turn,
  }))
}

fn from_matroska(
  file: console_core_video_decoding_matroska_container::MkvFile,
) -> Result<Read, ContainerFault> {
  let Ok(video) = matroska_video(&file);
  let audible = file
    .tracks
    .iter()
    .any(|track| track.kind == console_core_video_decoding_matroska_container::TrackKind::Audio);

  let subtitles = file
    .tracks
    .iter()
    .zip(0u32..)
    .filter_map(|(track, number)| {
      let written = match (track.kind, &track.codec) {
        (
          console_core_video_decoding_matroska_container::TrackKind::Subtitle,
          console_core_video_decoding_matroska_container::Codec::SubRip,
        ) => Written::SubRip,
        (
          console_core_video_decoding_matroska_container::TrackKind::Subtitle,
          console_core_video_decoding_matroska_container::Codec::WebVtt,
        ) => Written::WebVtt,
        (
          console_core_video_decoding_matroska_container::TrackKind::Subtitle,
          console_core_video_decoding_matroska_container::Codec::Ass { .. },
        ) => Written::Ass,
        (_, _) => return None,
      };

      Some(Subtitles {
        track: number,
        language: Language(match &track.language_bcp47 {
          Some(tagged) => tagged.clone(),
          None => track.language.clone(),
        }),
        name: track.name.clone(),
        written,
      })
    })
    .collect();

  let Ok(scale) = file.info.timestamp_scale.float();
  let Ok(measured) = file.duration_ns();

  let seconds = match file.info.duration {
    Some(ticks) => ticks * scale / NANOSECONDS,
    None => match measured {
      Some(nanoseconds) => {
        let Ok(nanoseconds_2) = nanoseconds.float();

        nanoseconds_2 / NANOSECONDS
      }
      None => 0.0,
    },
  };

  Ok(Read {
    container: Container::Matroska(Box::new(file)),
    video,
    sound: match ::core::primitive::bool::then_some(audible, ()) {
      ::core::option::Option::Some(()) => Sound::Audible,
      ::core::option::Option::None => Sound::Silent,
    },
    subtitles,
    seconds: Seconds(seconds),
  })
}

impl Video {
  pub(crate) fn start_for(&self, from: Seconds) -> Result<u32, Never> {
    let Ok(wanted) = toward_zero_i64(from.0 / self.a_tick.0.max(f64::MIN_POSITIVE));

    let at = self
      .samples
      .iter()
      .zip(0u32..)
      .filter(|(sample, _)| sample.key == Key::Yes && sample.pts <= wanted)
      .map(|(_, at)| at)
      .last();

    Ok(match at {
      Some(at_2) => at_2,
      None => 0,
    })
  }

  pub(crate) fn half_a_frame(&self) -> Result<Seconds, Never> {
    Ok(Seconds(0.5 / self.rate.0.max(1.0)))
  }

  pub(crate) fn seconds(&self, pts: i64) -> Result<Seconds, Never> {
    let Ok(ticks) = pts.float();

    Ok(Seconds(ticks * self.a_tick.0))
  }

  pub(crate) fn unit(
    &self,
    container: &Container,
    opened: &FileSource,
    at: u32,
  ) -> Result<Option<(Vec<u8>, i64)>, ContainerFault> {
    let Ok(position) = index(at);

    let sample = match self.samples.get(position) {
      Some(sample) => *sample,
      None => return Ok(None),
    };

    let Ok(track) = index(self.track);

    let bytes = match container {
      Container::Mpeg4(file) => match file.tracks.get(track) {
        Some(found) => found
          .read_sample(opened, at)
          .map_err(ContainerFault::Mpeg4)?,
        None => return Ok(None),
      },
      Container::Matroska(file) => file
        .read_sample(opened, u64::from(self.track), at)
        .map_err(ContainerFault::Matroska)?,
    };

    Ok(Some((bytes, sample.pts)))
  }
}

pub(crate) fn cues(
  container: &Container,
  opened: &FileSource,
  subtitles: &Subtitles,
) -> Result<Vec<Cue>, ContainerFault> {
  let file = match container {
    Container::Matroska(file) => file,
    Container::Mpeg4(_) => return Ok(Vec::new()),
  };

  let Ok(number) = index(subtitles.track);

  let track = match file.tracks.get(number) {
    Some(track) => track,
    None => return Ok(Vec::new()),
  };

  let Ok(tick) = a_tick(track);
  let mut cues = Vec::new();

  for (sample, position) in track.samples.iter().zip(0u32..) {
    let block = file
      .read_sample(opened, u64::from(subtitles.track), position)
      .map_err(ContainerFault::Matroska)?;
    let Ok(lines) = console_core_subtitle_files::said(&block, subtitles.written);
    let Ok(at) = sample.pts.float();
    let Ok(lasting) = sample.duration.float();
    let from = at * tick.0;

    let until = match ::core::primitive::bool::then_some(lasting > 0.0, ()) {
      ::core::option::Option::Some(()) => from + lasting * tick.0,
      ::core::option::Option::None => from + A_LINE_WITH_NO_END,
    };

    cues.push(Cue {
      from: Seconds(from),
      until: Seconds(until),
      lines,
    });
  }

  Ok(cues)
}
