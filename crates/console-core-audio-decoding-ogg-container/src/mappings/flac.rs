//! The FLAC mapping: the first packet is the stream information block behind a thirteen-byte
//! identification, the packets after it are metadata blocks until one starts with `0xff`, and
//! an audio packet is a frame whose header says how many samples it holds.

use std::cmp::Ordering;

use console_core_audio_decoding_free_lossless_audio_codec_and_vorbis_headers::flac::metadata::{
  MetadataBlockHeader, MetadataBlockType, StreamInfo, read_comment_block, read_picture_block,
};
use console_core_audio_decoding_free_lossless_audio_codec_and_vorbis_headers::flac::{
  read_block_size, read_coded_number,
};
use console_core_audio_decoding_interfaces::codecs::CodecParameters;
use console_core_audio_decoding_interfaces::errors::{Result, decode_error};
use console_core_audio_decoding_interfaces::meta::MetadataBuilder;
use console_core_byte_streams::{BufReader, MonitorStream, ReadBytes};
use console_core_checksums::crc8::Crc8Ccitt;
use console_core_number_conversion::fitted;

use super::MapResult;
use crate::stepping::Certain;

const OGG_FLAC_HEADER_PACKET_SIZE: u32 = 51;

pub struct FlacMapper {
  pub(super) codec_params: CodecParameters,
}

pub fn detect(buf: &[u8]) -> Result<Option<FlacMapper>> {
  let Ok(len) = fitted::<_, u32>(buf.len());

  match len {
    OGG_FLAC_HEADER_PACKET_SIZE => {}
    _wrong_length => return Ok(None),
  }

  let Ok(mut reader) = BufReader::new(buf);
  let mut identification = [0u8; 13];

  reader.read_buf_exact(&mut identification)?;

  detect_with_identification(&mut reader, identification)
}

fn detect_with_identification(
  reader: &mut BufReader<'_>,
  identification: [u8; 13],
) -> Result<Option<FlacMapper>> {
  match identification {
    [
      0x7f,
      b'F',
      b'L',
      b'A',
      b'C',
      1,
      _minor,
      _headers_high,
      _headers_low,
      b'f',
      b'L',
      b'a',
      b'C',
    ] => {}
    _other => return Ok(None),
  }

  let header = MetadataBlockHeader::read(reader)?;

  match header.block_type {
    MetadataBlockType::StreamInfo => {}
    MetadataBlockType::Padding
    | MetadataBlockType::Application
    | MetadataBlockType::SeekTable
    | MetadataBlockType::VorbisComment
    | MetadataBlockType::Cuesheet
    | MetadataBlockType::Picture
    | MetadataBlockType::Unknown(_) => return Ok(None),
  }

  detect_with_header(reader, &header)
}

fn detect_with_header(
  reader: &mut BufReader<'_>,
  header: &MetadataBlockHeader,
) -> Result<Option<FlacMapper>> {
  match u64::from(header.block_len) {
    StreamInfo::BLOCK_SIZE => {}
    _ => return Ok(None),
  }

  let extra_data = reader.read_boxed_slice_exact(u64::from(header.block_len))?;
  let (_stream_info, codec_params) = StreamInfo::read_with_codec_parameters(extra_data)?;

  Ok(Some(FlacMapper { codec_params }))
}

fn check_frame_number<B: ReadBytes>(reader: &mut B) -> Result<()> {
  let decoded = read_coded_number(reader)?;

  match decoded {
    Some(frame) => match frame.cmp(&0x7fff_ffff) {
      Ordering::Greater => decode_error("ogg (flac): frame sequence number exceeds 31-bits"),
      Ordering::Less | Ordering::Equal => Ok(()),
    },
    None => decode_error("ogg (flac): frame sequence number is not valid"),
  }
}

fn check_sample_number<B: ReadBytes>(reader: &mut B) -> Result<()> {
  let decoded = read_coded_number(reader)?;

  match decoded {
    Some(sample) => match sample.cmp(&0xff_ffff_ffff) {
      Ordering::Greater => decode_error("ogg (flac): sample sequence number exceeds 36-bits"),
      Ordering::Less | Ordering::Equal => Ok(()),
    },
    None => decode_error("ogg: sample sequence number is not valid"),
  }
}

fn frame_duration(buf: &[u8]) -> Result<u64> {
  let Ok(crc8) = Crc8Ccitt::new(0);
  let Ok(frame) = BufReader::new(buf);
  let Ok(mut reader) = MonitorStream::new(frame, crc8);
  let sync = reader.read_be_u16()?;

  match sync & 0xfffc {
    0xfff8 => {}
    _out_of_sync => return decode_error("ogg (flac): header is not synchronized"),
  }

  let desc = reader.read_be_u16()?;

  match desc & 0x0001 {
    1 => return decode_error("ogg (flac): frame header reserved bit is not set to 1"),
    _clear => {}
  }

  match sync & 0x1 {
    0 => {
      check_frame_number(&mut reader)?;
    }
    _variable => {
      check_sample_number(&mut reader)?;
    }
  }

  let block_size = read_block_size(u32::from((desc & 0xf000).wrapping_shr(12)), &mut reader)?;

  match (desc & 0x0f00).wrapping_shr(8) {
    0xc => {
      reader.read_u8()?;
    }
    0xd | 0xe => {
      reader.read_be_u16()?;
    }
    _unwritten => {}
  }

  let Ok(monitor) = reader.monitor();
  let Ok(crc8_computed) = monitor.crc();
  let Ok(mut rest) = reader.into_inner();
  let crc8_expected = rest.read_u8()?;

  match crc8_expected.cmp(&crc8_computed) {
    Ordering::Equal => Ok(u64::from(block_size)),
    Ordering::Less | Ordering::Greater => {
      decode_error("ogg (flac): computed frame header CRC does not match expected CRC")
    }
  }
}

pub fn packet_duration(packet: &[u8]) -> Certain<u64> {
  Ok(match frame_duration(packet) {
    Ok(duration) => duration,
    Err(_malformed) => 0,
  })
}

fn metadata(packet: &[u8]) -> Result<MapResult> {
  let Ok(mut reader) = BufReader::new(packet);
  let header = MetadataBlockHeader::read(&mut reader)?;

  match header.block_type {
    MetadataBlockType::VorbisComment => {
      let Ok(mut builder) = MetadataBuilder::new();

      read_comment_block(&mut reader, &mut builder)?;

      let Ok(value_1) = builder.metadata();

      Ok(MapResult::Metadata(value_1))
    }
    MetadataBlockType::Picture => metadata_for_picture(&mut reader),
    MetadataBlockType::StreamInfo
    | MetadataBlockType::Padding
    | MetadataBlockType::Application
    | MetadataBlockType::SeekTable
    | MetadataBlockType::Cuesheet
    | MetadataBlockType::Unknown(_) => Ok(MapResult::Skipped),
  }
}

fn metadata_for_picture(reader: &mut BufReader<'_>) -> Result<MapResult> {
  let Ok(mut builder) = MetadataBuilder::new();

  read_picture_block(reader, &mut builder)?;

  let Ok(value_2) = builder.metadata();

  Ok(MapResult::Metadata(value_2))
}

impl FlacMapper {
  pub fn map_packet(&mut self, packet: &[u8]) -> Result<MapResult> {
    let Ok(mut packet_reader) = BufReader::new(packet);
    let packet_type = packet_reader.read_u8()?;

    match packet_type {
      0xff => {
        let Ok(dur) = packet_duration(packet);

        Ok(MapResult::Audio { dur })
      }
      0x00 | 0x80 => Ok(MapResult::Skipped),
      _block => metadata(packet),
    }
  }
}
