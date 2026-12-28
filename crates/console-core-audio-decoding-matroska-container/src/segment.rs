//! The master elements of a segment, read out of the bytes of each.
//!
//! A master element is cut into its children by `Children`, which hands back a
//! child's id and its payload and ends at the end of the parent, so each reader
//! here is one `for` over the children with a `match` on the id. What a child
//! must carry is said at the end, by the `Missing` it is answered with.

use console_core_audio_decoding_interfaces::meta::{
  MetadataBuilder, MetadataRevision, Tag, Value,
};
use console_core_extensible_binary_meta_language::{Children, float, string, uint};
use console_core_iteration::reject::*;
use console_core_matroska_blocks::elements::{
  MissingSeekField, SeekEntry, audio_track_fields, cue_track_position, seek_entries,
};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_u32;

use crate::fault::{DecodeError, MissingElement, Unsupported};
use crate::identifiers;

#[derive(Debug)]
pub(crate) struct AudioElement {
  pub(crate) sample_rate_hz: u32,
  pub(crate) channels: u64,
  pub(crate) bit_depth: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct TrackElement {
  pub(crate) number: u64,
  pub(crate) language: Option<String>,
  pub(crate) codec_id: String,
  pub(crate) codec_private: Option<Box<[u8]>>,
  pub(crate) audio: Option<AudioElement>,
  pub(crate) default_duration: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct InfoElement {
  pub(crate) timestamp_scale: u64,
  pub(crate) duration: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CuePointElement {
  pub(crate) time: u64,
  pub(crate) cluster_position: u64,
}

#[derive(Debug)]
pub(crate) struct BlockGroupElement {
  pub(crate) data: Box<[u8]>,
  pub(crate) duration: Option<u64>,
}

pub(crate) fn read_doc_type(data: &[u8]) -> Result<String, DecodeError> {
  let mut doc_type = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::DOC_TYPE => {
        let Ok(read) = string(child.data);

        doc_type = Some(read);
      }
      _ => {}
    }
  }

  doc_type.ok_or(DecodeError::Unsupported(Unsupported::InvalidEbml))
}

pub(crate) fn read_tracks(data: &[u8]) -> Result<Vec<TrackElement>, DecodeError> {
  Children::from(data)
    .reject(|child| child.id != identifiers::TRACK_ENTRY)
    .map(|child| read_track(child.data))
    .collect()
}

fn read_track(data: &[u8]) -> Result<TrackElement, DecodeError> {
  let mut number = None;
  let mut uid = None;
  let mut language = None;
  let mut codec_id = None;
  let mut codec_private = None;
  let mut audio = None;
  let mut default_duration = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::TRACK_NUMBER => {
        let Ok(read) = uint(child.data);

        number = Some(read);
      }
      identifiers::TRACK_UID => {
        let Ok(read) = uint(child.data);

        uid = Some(read);
      }
      identifiers::LANGUAGE => {
        let Ok(read) = string(child.data);

        language = Some(read);
      }
      identifiers::CODEC_ID => {
        let Ok(read) = string(child.data);

        codec_id = Some(read);
      }
      identifiers::CODEC_PRIVATE => codec_private = Some(Box::from(child.data)),
      identifiers::AUDIO => {
        let Ok(parsed) = read_audio(child.data);

        audio = Some(parsed);
      }
      identifiers::DEFAULT_DURATION => {
        let Ok(read) = uint(child.data);

        default_duration = Some(read);
      }
      _ => {}
    }
  }

  let number_2 = number.ok_or(DecodeError::Absent(MissingElement::TrackNumber))?;
  let _uid = uid.ok_or(DecodeError::Absent(MissingElement::TrackUid))?;
  let codec_id_2 = codec_id.ok_or(DecodeError::Absent(MissingElement::CodecId))?;

  Ok(TrackElement {
    number: number_2,
    language,
    codec_id: codec_id_2,
    codec_private,
    audio,
    default_duration,
  })
}

fn read_audio(data: &[u8]) -> Result<AudioElement, Never> {
  let Ok(fields) = audio_track_fields(data);
  let Ok(sample_rate_hz) = toward_zero_u32(fields.sampling_frequency.0.round());

  Ok(AudioElement {
    sample_rate_hz,
    channels: fields.channels,
    bit_depth: fields.bit_depth,
  })
}

pub(crate) fn read_info(data: &[u8]) -> Result<InfoElement, Never> {
  let mut timestamp_scale = None;
  let mut duration = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::TIMESTAMP_SCALE => {
        let Ok(read) = uint(child.data);

        timestamp_scale = Some(read);
      }
      identifiers::DURATION => {
        let Ok(read) = float(child.data);

        duration = Some(read);
      }
      _ => {}
    }
  }

  read_duration(timestamp_scale, duration)
}

fn read_duration(
  timestamp_scale: Option<u64>,
  duration: Option<f64>,
) -> Result<InfoElement, Never> {
  Ok(InfoElement {
    timestamp_scale: match timestamp_scale {
      Some(scale) => scale,
      None => 1_000_000,
    },
    duration,
  })
}

pub(crate) fn read_seek_head(data: &[u8]) -> Result<Vec<SeekEntry>, DecodeError> {
  let Ok(entries) = seek_entries(data);

  entries
    .map(|entry| {
      entry.map_err(|missing| {
        DecodeError::Absent(match missing {
          MissingSeekField::Identifier => MissingElement::SeekId,
          MissingSeekField::Position => MissingElement::SeekPosition,
        })
      })
    })
    .collect()
}

pub(crate) fn read_cues(data: &[u8]) -> Result<Vec<CuePointElement>, DecodeError> {
  Children::from(data)
    .reject(|child| child.id != identifiers::CUE_POINT)
    .map(|child| read_cue_point(child.data))
    .collect()
}

fn read_cue_point(data: &[u8]) -> Result<CuePointElement, DecodeError> {
  let mut time = None;
  let mut cluster_position = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::CUE_TIME => {
        let Ok(read) = uint(child.data);

        time = Some(read);
      }
      identifiers::CUE_TRACK_POSITIONS => {
        let position = read_cue_track_positions(child.data)?;

        cluster_position = Some(position);
      }
      _ => {}
    }
  }

  read_cluster_position(time, cluster_position)
}

fn read_cluster_position(
  time: Option<u64>,
  cluster_position: Option<u64>,
) -> Result<CuePointElement, DecodeError> {
  let time_2 = time.ok_or(DecodeError::Absent(MissingElement::CueTime))?;
  let cluster_position_2 =
    cluster_position.ok_or(DecodeError::Absent(MissingElement::CuePositions))?;

  Ok(CuePointElement {
    time: time_2,
    cluster_position: cluster_position_2,
  })
}

fn read_cue_track_positions(data: &[u8]) -> Result<u64, DecodeError> {
  let Ok(position) = cue_track_position(data);

  let _track = position
    .track
    .ok_or(DecodeError::Absent(MissingElement::CueTrack))?;
  position
    .cluster_position
    .ok_or(DecodeError::Absent(MissingElement::CueClusterPosition))
}

pub(crate) fn read_block_group(data: &[u8]) -> Result<BlockGroupElement, DecodeError> {
  let mut block = None;
  let mut duration = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::BLOCK => block = Some(Box::from(child.data)),
      identifiers::BLOCK_DURATION => {
        let Ok(read) = uint(child.data);

        duration = Some(read);
      }
      _ => {}
    }
  }

  let data_2 = block.ok_or(DecodeError::Absent(MissingElement::Block))?;

  Ok(BlockGroupElement {
    data: data_2,
    duration,
  })
}

pub(crate) fn read_tags(data: &[u8]) -> Result<MetadataRevision, DecodeError> {
  let Ok(mut metadata) = MetadataBuilder::new();

  for tag in Children::from(data).reject(|child| child.id != identifiers::TAG) {
    for simple in Children::from(tag.data).reject(|child| child.id != identifiers::SIMPLE_TAG) {
      let (name, value) = read_simple_tag(simple.data)?;

      let Ok(value_1) = Tag::new(None, &name, value);

      let Ok(_configured_add_tag) = metadata.add_tag(value_1);
    }
  }

  let Ok(value_2) = metadata.metadata();

  Ok(value_2)
}

fn read_simple_tag(data: &[u8]) -> Result<(String, Value), DecodeError> {
  let mut name = None;
  let Ok(value) = read_child(data, &mut name);

  let name_2 = name.ok_or(DecodeError::Absent(MissingElement::TagName))?;
  let value_2 = value.ok_or(DecodeError::Absent(MissingElement::TagValue))?;

  Ok((name_2, value_2))
}

fn read_child(data: &[u8], name: &mut Option<String>) -> Result<Option<Value>, Never> {
  let mut value = None;

  for child in Children::from(data) {
    match child.id {
      identifiers::TAG_NAME => {
        let Ok(read) = string(child.data);

        *name = Some(read);
      }
      identifiers::TAG_STRING => {
        let Ok(read) = string(child.data);

        value = Some(Value::String(read));
      }
      identifiers::TAG_BINARY => value = Some(Value::Binary(Box::from(child.data))),
      _ => {}
    }
  }

  Ok(value)
}
