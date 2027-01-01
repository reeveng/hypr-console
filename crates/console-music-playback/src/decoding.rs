//! A song read into samples here, rather than by an ffmpeg at the far end of a
//! pipe.
//!
//! The container probe and codec registry come from
//! `console-core-audio-decoding`. The player opens the selected track through
//! that registry and passes the same packets to every decoder.
//!
//! What comes out is the song at its own rate and with its own channels, and
//! the sink is told those rather than told forty-eight thousand and two.
//! PipeWire resamples and downmixes whatever it is handed already; ffmpeg was
//! asked to do it first only because a pipe of raw samples has no header to
//! say what is in it, and a sink started after the first block is decoded can
//! be told. The rate and the channels are the first block's rather than what
//! the container declares, because some containers declare nothing until a
//! frame is read.
//!
//! A start part of the way into a song is a seek to the packet at or before
//! the second asked for, and what that packet holds before the second is
//! decoded and dropped rather than played. Decoding it keeps the decoder's
//! state warm, which MP3 needs and every codec tolerates; playing it would
//! start a resumed song a fraction of a second behind where it was paused.
//!
//! A packet that will not decode is stepped over, the way a player meets a
//! scratch. A container that will not give the next packet is the end of the
//! song, said on the way out, because a song that cannot go on is one the
//! playlist should move past rather than one the player should sit on.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_audio_decoding::core::audio::{AudioBufferRef, SampleBuffer};
use console_core_audio_decoding::core::codecs::{
  CODEC_TYPE_NULL, CodecParameters, Decoder, DecoderOptions, StreamStart,
};
use console_core_audio_decoding::core::errors::Error;
use console_core_audio_decoding::core::formats::{
  FormatOptions, FormatReader, Packet, SeekMode, SeekTo, Track,
};
use console_core_audio_decoding::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use console_core_audio_decoding::core::meta::MetadataOptions;
use console_core_audio_decoding::core::probe::{Hint, ProbeResult};
use console_core_audio_decoding::core::units::{Time, TimeBase};
use console_core_audio_decoding::soundtrack::{Cursor, Soundtrack};
use console_core_audio_decoding::{codec_registry, format_probe};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{Float, index, toward_zero_u64};
use std::cmp::Ordering;
use std::fmt;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug)]
pub enum Undecoded {
  Unopened(std::io::Error),
  Unrecognized(Error),
  Silent,
  Unsupported(Error),
  Unseekable(Error),
}

impl fmt::Display for Undecoded {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Undecoded::Unopened(fault) => write!(formatter, "opening it: {fault}"),
      Undecoded::Unrecognized(fault) => {
        write!(formatter, "it is no container this player reads: {fault}")
      }
      Undecoded::Silent => write!(formatter, "it holds no sound"),
      Undecoded::Unsupported(fault) => write!(
        formatter,
        "its sound is in no codec this player can hear: {fault}"
      ),
      Undecoded::Unseekable(fault) => write!(formatter, "going part of the way in: {fault}"),
    }
  }
}

impl std::error::Error for Undecoded {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
  pub rate: u32,
  pub channels: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
  pub samples: Vec<f32>,
  pub format: Format,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Start {
  AtTheBeginning,
  At(f64),
}

enum Audio {
  Block(Block),
  Empty,
  Skipped(Error),
  End,
}

struct SkippedPackets {
  count: u64,
  first: Error,
}

pub struct Decoding {
  reader: Packets,
  voice: Box<dyn Decoder>,
  track: u32,
  base: Option<TimeBase>,
  start: Start,
  skipped: Option<SkippedPackets>,
}

enum Packets {
  Stream(Box<dyn FormatReader>),
  Movie {
    source: Arc<dyn Soundtrack>,
    next: u32,
  },
}

impl Packets {
  fn decoding(mut self, track: Track, from: crate::Seconds) -> Result<Decoding, Undecoded> {
    let Ok(start) = start_at(from);
    let voice = voice(&track.codec_params, start)?;
    match &mut self {
      Self::Stream(reader) => {
        sought(reader.as_mut(), track.id, start).map_err(Undecoded::Unseekable)?;
      }
      Self::Movie { .. } => {}
    }

    Ok(Decoding {
      reader: self,
      voice,
      track: track.id,
      base: track.codec_params.time_base,
      start,
      skipped: None,
    })
  }

  fn next(&mut self, track: u32) -> Result<Packet, Error> {
    match self {
      Self::Stream(reader) => reader.next_packet(),
      Self::Movie { source, next } => {
        let packet = source.packet(Cursor {
          track,
          sample: *next,
        })?;
        *next = next
          .checked_add(1)
          .ok_or(Error::LimitError("soundtrack packet count"))?;
        Ok(packet)
      }
    }
  }
}

/// Start or resume from the movie index. The music-only path still streams
/// through its format reader and never pays for a video sample table.
pub fn soundtrack(
  source: Arc<dyn Soundtrack>,
  from: crate::Seconds,
) -> Result<Decoding, Undecoded> {
  let selected = source
    .select(Time::from(from.0))
    .map_err(Undecoded::Unrecognized)?;
  let selected = selected.ok_or(Undecoded::Silent)?;
  let packets = Packets::Movie {
    source,
    next: selected.first_sample,
  };
  packets.decoding(selected.track, from)
}

#[must_use = "this effect does nothing until it is run"]
pub fn opened<Dependency: console_operating_system_atomic_writes::filesystem::FileSystem>(
  song: &Path,
  position: crate::Seconds,
) -> impl console_operating_system_atomic_writes::Effect<Decoding, Undecoded, Dependency> {
  move |files: &mut Dependency| open_song(song, position, files)
}

fn open_song(
  song: &Path,
  from: crate::Seconds,
  files: &mut impl console_operating_system_atomic_writes::filesystem::FileSystem,
) -> Result<Decoding, Undecoded> {
  use console_operating_system_atomic_writes::Effect;

  let file = console_operating_system_atomic_writes::filesystem::open_read_only(song)
    .run(files)
    .map_err(Undecoded::Unopened)?;
  let Ok(source) = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
  let probed = probe_song(song, source)?;

  decode_probed(probed, from)
}

fn probe_song(song: &Path, source: MediaSourceStream) -> Result<ProbeResult, Undecoded> {
  let Ok(mut hint) = Hint::new();

  match song.extension().and_then(|extension| extension.to_str()) {
    Some(extension) => {
      let Ok(_configured_extension) = hint.with_extension(extension);
    }
    None => {}
  }

  let Ok(probe) = format_probe();

  probe
    .format(
      &hint,
      source,
      &FormatOptions::default(),
      &MetadataOptions::default(),
    )
    .map_err(Undecoded::Unrecognized)
}

fn decode_probed(probed: ProbeResult, from: crate::Seconds) -> Result<Decoding, Undecoded> {
  let reader = probed.format;
  let Ok(tracks) = reader.tracks();
  let track = tracks
    .iter()
    .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
    .cloned()
    .ok_or(Undecoded::Silent)?;
  Packets::Stream(reader).decoding(track, from)
}

fn start_at(crate::Seconds(from): crate::Seconds) -> Result<Start, Never> {
  Ok(match from.partial_cmp(&0.0) {
    Some(Ordering::Greater) => Start::At(from),
    Some(Ordering::Less) | Some(Ordering::Equal) | None => Start::AtTheBeginning,
  })
}

fn voice(params: &CodecParameters, start: Start) -> Result<Box<dyn Decoder>, Undecoded> {
  let Ok(registry) = codec_registry();
  let stream_start = match start {
    Start::AtTheBeginning => StreamStart::Beginning,
    Start::At(_) => StreamStart::AfterSeek,
  };

  registry
    .make(
      params,
      &DecoderOptions {
        start: stream_start,
        ..DecoderOptions::default()
      },
    )
    .map_err(Undecoded::Unsupported)
}

fn sought(reader: &mut dyn FormatReader, track: u32, start: Start) -> Result<(), Error> {
  match start {
    Start::AtTheBeginning => Ok(()),
    Start::At(second) => {
      let to = SeekTo::Time {
        time: Time::from(second),
        track_id: Some(track),
      };
      let _where_it_landed_is_read_off_each_packet = reader.seek(SeekMode::Accurate, to)?;

      Ok(())
    }
  }
}

impl Decoding {
  #[must_use = "this effect does nothing until it is run"]
  pub fn decoded() -> impl console_operating_system_atomic_writes::Effect<Option<Block>, Never, Self> {
    Self::read_block
  }

  fn read_block(&mut self) -> Result<Option<Block>, Never> {
    let found = console_core_iteration::iterate(self, |decoding| {
      let Ok(heard) = decoding.heard();

      after_heard(decoding, heard)
    });

    Ok(match found {
      Ok(block) => block,
      Err(_endless) => None,
    })
  }
}

fn after_heard(
  decoding: &mut Decoding,
  heard: Audio,
) -> Result<Step<&mut Decoding, Option<Block>>, Never> {
  Ok(match heard {
    Audio::Block(block) => Step::Halt(Some(block)),
    Audio::Empty => Step::Again(decoding),
    Audio::Skipped(fault) => {
      let Ok(()) = remember_skip(decoding, fault);

      Step::Again(decoding)
    }
    Audio::End => Step::Halt(None),
  })
}

fn remember_skip(decoding: &mut Decoding, fault: Error) -> Result<(), Never> {
  match &mut decoding.skipped {
    Some(skipped) => skipped.count = skipped.count.within_limits_add(1),
    None => {
      decoding.skipped = Some(SkippedPackets {
        count: 1,
        first: fault,
      })
    }
  }

  Ok(())
}

impl Decoding {
  fn heard(&mut self) -> Result<Audio, Never> {
    let packet = match self.reader.next(self.track) {
      Ok(packet) => packet,
      Err(fault) => return ended(&fault),
    };

    self.heard_packet(packet)
  }

  fn heard_packet(&mut self, packet: Packet) -> Result<Audio, Never> {
    let Ok(track) = packet.track_id();

    match track.cmp(&self.track) {
      Ordering::Equal => self.heard_track(packet),
      Ordering::Less | Ordering::Greater => Ok(Audio::Empty),
    }
  }

  fn heard_track(&mut self, packet: Packet) -> Result<Audio, Never> {
    let Ok(voiced) = match self.voice.decode(&packet).and_then(native_audio) {
      Ok(audio) => Ok(audio),
      Err(fault) => refused(fault),
    };

    match voiced {
      Audio::Block(block) => self.kept(&packet, block),
      interrupted @ (Audio::Empty | Audio::Skipped(_) | Audio::End) => Ok(interrupted),
    }
  }

  fn kept(&self, packet: &Packet, block: Block) -> Result<Audio, Never> {
    let until = match (self.start, self.base) {
      (Start::At(second), Some(_)) => second,
      (Start::At(_), None) | (Start::AtTheBeginning, _) => return Ok(Audio::Block(block)),
    };
    let Ok(stamp) = packet.ts();
    let Ok(at) = base_seconds(self.base, stamp);
    let Ok(dropped) = toward_zero_u64((until - at) * f64::from(block.format.rate));
    let Ok(from) = index(dropped.within_limits_multiply(u64::from(block.format.channels)));

    Ok(match block.samples.get(from..) {
      Some([]) | None => Audio::Empty,
      Some(kept) => Audio::Block(Block {
        samples: kept.to_vec(),
        ..block
      }),
    })
  }
}

fn base_seconds(base: Option<TimeBase>, ts: u64) -> Result<f64, Never> {
  let time = match base {
    Some(base_2) => base_2.calc_time(ts),
    None => Time::new(0, 0.0),
  };
  let Ok(time_2) = time;
  let Ok(seconds) = time_2.seconds.float();

  Ok(seconds + f64::from(time_2.frac))
}

fn ended(fault: &Error) -> Result<Audio, Never> {
  match fault {
    Error::IoError(fault_2) => match fault_2.kind().cmp(&ErrorKind::UnexpectedEof) {
      ::core::cmp::Ordering::Equal => {}
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        console_core_logging::warn!("the song stops short: {fault}", fault = fault_2)
      }
    },
    Error::DecodeError(_)
    | Error::SeekError(_)
    | Error::Unsupported(_)
    | Error::LimitError(_)
    | Error::ResetRequired => {
      console_core_logging::warn!("the song stops short: {fault}");
    }
  }

  Ok(Audio::End)
}

fn native_audio(decoded: AudioBufferRef<'_>) -> Result<Audio, Error> {
  let Ok(spec) = decoded.spec();
  let spec_2 = *spec;
  let Ok(frames) = decoded.frames();
  let mut buffer = SampleBuffer::<f32>::new(u64::from(frames), spec_2)?;

  buffer.copy_interleaved_ref(decoded)?;

  let Ok(samples) = buffer.samples();
  let Ok(channels) = spec_2.channel_count();

  Ok(Audio::Block(Block {
    samples: samples.to_vec(),
    format: Format {
      rate: spec_2.rate,
      channels,
    },
  }))
}

fn refused(fault: Error) -> Result<Audio, Never> {
  match fault {
    Error::DecodeError(_) | Error::IoError(_) => Ok(Audio::Skipped(fault)),
    Error::SeekError(_) | Error::Unsupported(_) | Error::LimitError(_) | Error::ResetRequired => {
      ended(&fault)
    }
  }
}

impl Drop for Decoding {
  fn drop(&mut self) {
    match &self.skipped {
      Some(skipped) => console_core_logging::warn!(
        "skipped {} audio packets during playback. First failure was {}",
        skipped.count,
        skipped.first
      ),
      None => {}
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_number_conversion::fitted;

  const TONE_PEAK: f32 = 0.092;

  fn every(decoding: &mut Decoding) -> Result<Vec<Block>, Never> {
    let gathered =
      console_core_iteration::iterate((decoding, Vec::new()), |(decoding_2, mut blocks)| {
        let Ok(next) = console_operating_system_atomic_writes::Effect::run(Decoding::decoded(), decoding_2);

        Ok(match next {
          Some(block) => {
            blocks.push(block);

            Step::Again((decoding_2, blocks))
          }
          None => Step::Halt(blocks),
        })
      });

    Ok(match gathered {
      Ok(blocks) => blocks,
      Err(_endless) => Vec::new(),
    })
  }

  fn frames(blocks: &[Block]) -> Result<u64, Never> {
    let samples: u64 = blocks
      .iter()
      .map(|block| {
        let Ok(samples) = fitted::<_, u64>(block.samples.len());

        samples
      })
      .sum();
    let channels = blocks.first().map(|block| u64::from(block.format.channels));

    Ok(
      match channels.and_then(|channels_2| samples.checked_div(channels_2)) {
        Some(frames) => frames,
        None => 0,
      },
    )
  }

  fn peak(blocks: &[Block]) -> Result<f32, Never> {
    Ok(
      blocks
        .iter()
        .flat_map(|block| block.samples.iter())
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs())),
    )
  }

  fn a_rising_wave() -> Result<Vec<u8>, Never> {
    let rising: Vec<i16> = (0_i16..8_000).collect();

    crate::tags::tests::a_wave(&rising)
  }

  fn written(
    named: &str,
    bytes: &[u8],
  ) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh(named),
    )?;
    let sample = folder.join("sample");
    let at = match Path::new(named).extension() {
      Some(extension) => sample.with_extension(extension),
      None => sample,
    };

    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::whole(&at, bytes))?;

    Ok(at)
  }

  #[test]
  fn an_opus_song_is_heard_at_forty_eight_thousand_in_stereo_for_as_long_as_it_lasts()
  -> Result<(), Box<dyn std::error::Error>> {
    let song = written(
      "music-player-a-tone.opus",
      include_bytes!("../fixtures/a-tone.opus"),
    )?;
    let mut decoding =
      console_operating_system_atomic_writes::LocalFiles::run(opened(&song, crate::Seconds(0.0)))?;
    let Ok(blocks) = every(&mut decoding);
    let Ok(heard) = frames(&blocks);
    let Ok(peak) = peak(&blocks);
    let first = blocks.first().ok_or("no sound came out of the song")?;

    assert_eq!(
      first.format,
      Format {
        rate: 48_000,
        channels: 2
      }
    );
    assert!(
      heard.abs_diff(24_000) < 1_000,
      "half a second came out as {heard} frames"
    );
    assert!(
      (peak - TONE_PEAK).abs() < 0.005,
      "the tone peaks at {peak} rather than at -20.7 dB"
    );

    Ok(())
  }

  #[test]
  fn an_opus_film_track_is_heard_out_of_matroska_the_same_way()
  -> Result<(), Box<dyn std::error::Error>> {
    let film = written(
      "music-player-a-tone.webm",
      include_bytes!("../fixtures/a-tone.webm"),
    )?;
    let mut decoding =
      console_operating_system_atomic_writes::LocalFiles::run(opened(&film, crate::Seconds(0.0)))?;
    let Ok(blocks) = every(&mut decoding);
    let Ok(heard) = frames(&blocks);
    let Ok(peak) = peak(&blocks);

    assert!(
      heard.abs_diff(24_000) < 1_000,
      "half a second came out as {heard} frames"
    );
    assert!(
      (peak - TONE_PEAK).abs() < 0.005,
      "the tone peaks at {peak} rather than at -20.7 dB"
    );

    Ok(())
  }

  #[test]
  fn a_start_part_of_the_way_in_begins_on_the_sample_it_was_asked_for()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(rising) = a_rising_wave();
    let song = written("music-player-rising.wav", &rising)?;
    let mut decoding =
      console_operating_system_atomic_writes::LocalFiles::run(opened(&song, crate::Seconds(0.5)))?;
    let Ok(blocks) = every(&mut decoding);
    let Ok(heard) = frames(&blocks);
    let first = blocks
      .first()
      .and_then(|block| block.samples.first())
      .ok_or("nothing after half a second")?;
    let expected = 4_000.0 / 32_768.0;

    assert_eq!(heard, 4_000);
    assert!(
      (first - expected).abs() < 2.0 / 32_768.0,
      "began on {first}, which is not the sample half a second in"
    );

    Ok(())
  }

  #[test]
  fn what_is_not_a_song_is_said_so() -> Result<(), Box<dyn std::error::Error>> {
    let song = written("music-player-not-a-song.opus", b"<html>not found</html>")?;

    assert!(matches!(
      console_operating_system_atomic_writes::LocalFiles::run(opened(&song, crate::Seconds(0.0))),
      Err(Undecoded::Unrecognized(_))
    ));

    Ok(())
  }
}
