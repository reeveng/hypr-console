//! The tags, the pictures and the length kept inside an audio file, read from
//! a reader the caller opened, and an ID3v2 tag written into a WAVE file's
//! bytes. The `playback` feature provides the tag readers used by demuxers.
//! Both entry points share the byte layouts of ID3v2, Vorbis comments and
//! FLAC picture blocks.
//!
//! The crate began as lofty, by Serial under MIT or Apache-2.0, carried in
//! `forks/`. The music player is what asks: what a song is called, who made
//! it, how long it is and the picture on its cover. So what is kept is what a
//! reading of those needs, format by format, with lofty's answers -- which
//! tag wins, which field means what, how long a stream with no length in it
//! is -- held by the goldens in `tests/fixtures` rather than re-argued. What
//! nothing asked was left behind: the format-specific tag types and their
//! accessors, every writer but the one, AIFF, APE files, WavPack, Musepack
//! and Speex, the properties beyond the length, and the options that turned
//! parts of a read off.
//!
//! The extension decides the format, as it did for the player through lofty,
//! and the caller opens the file and hands in what reads it, so a crate with
//! no machine in it never names one. A file is read in the place its format
//! keeps each part: the tags where they are written and the audio frames
//! only as far as a length needs.
//!
//! Writing is bytes in and bytes out, so the caller decides how the file is
//! replaced and can do it whole.

#![forbid(unsafe_code)]

#[cfg(any(feature = "file", feature = "playback"))]
mod genres;
#[cfg(any(feature = "file", feature = "playback"))]
mod id3v2_fields;
#[cfg(feature = "playback")]
pub mod playback;
#[cfg(any(feature = "file", feature = "playback"))]
mod xiph;

#[cfg(feature = "file")]
mod aac;
#[cfg(feature = "file")]
mod ape;
#[cfg(feature = "file")]
mod bytes;
#[cfg(feature = "file")]
mod duration;
#[cfg(feature = "file")]
mod fault;
#[cfg(feature = "file")]
mod flac;
#[cfg(feature = "file")]
mod id3v1;
#[cfg(feature = "file")]
mod id3v2;
#[cfg(feature = "file")]
mod keys;
#[cfg(feature = "file")]
mod mp4;
#[cfg(feature = "file")]
mod mpeg;
#[cfg(feature = "file")]
mod ogg;
#[cfg(feature = "file")]
mod picture;
#[cfg(feature = "file")]
mod tag;
#[cfg(feature = "file")]
mod text;
#[cfg(feature = "file")]
mod vorbis_comments;
#[cfg(feature = "file")]
mod wave;

#[cfg(feature = "file")]
use std::io::{Read, Seek};
#[cfg(feature = "file")]
use std::path::Path;

#[cfg(feature = "file")]
use console_core_never::Never;
#[cfg(feature = "file")]
use console_core_time::Duration;

#[cfg(feature = "file")]
pub use fault::{FileEncodingError, FileParseError, Malformed};
#[cfg(feature = "file")]
pub use keys::ItemKey;
#[cfg(feature = "file")]
pub use picture::{Picture, PictureMime, PictureType};
#[cfg(feature = "file")]
pub use tag::{Tag, TagItem, TagType};
#[cfg(feature = "file")]
pub use wave::tagged_wave;

#[cfg(feature = "file")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileType {
  Aac,
  Flac,
  Mp4,
  Mpeg,
  Opus,
  Vorbis,
  Wav,
}

#[cfg(feature = "file")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggedFile {
  pub file_type: FileType,
  pub duration: Duration,
  pub tags: Vec<Tag>,
}

#[cfg(feature = "file")]
pub(crate) struct Contents {
  pub(crate) duration: Duration,
  pub(crate) tags: Vec<Tag>,
}

#[cfg(feature = "file")]
impl FileType {
  pub fn named(path: &Path) -> Result<Option<FileType>, Never> {
    let extension = match path.extension().map(std::ffi::OsStr::to_str) {
      Some(Some(extension)) => extension.to_ascii_lowercase(),
      Some(None) | None => return Ok(None),
    };

    Ok(match extension.as_str() {
      "aac" => Some(FileType::Aac),
      "flac" => Some(FileType::Flac),
      "mp4" | "m4a" | "m4b" | "m4p" | "m4r" | "m4v" | "3gp" => Some(FileType::Mp4),
      "mp3" | "mp2" | "mp1" => Some(FileType::Mpeg),
      "opus" => Some(FileType::Opus),
      "ogg" => Some(FileType::Vorbis),
      "wav" | "wave" => Some(FileType::Wav),
      _unknown => None,
    })
  }

  pub fn primary_tag_type(self) -> Result<TagType, Never> {
    Ok(match self {
      FileType::Aac | FileType::Mpeg | FileType::Wav => TagType::Id3v2,
      FileType::Flac | FileType::Opus | FileType::Vorbis => TagType::VorbisComments,
      FileType::Mp4 => TagType::Mp4Ilst,
    })
  }
}

#[cfg(feature = "file")]
impl TaggedFile {
  pub fn primary_tag(&self) -> Result<Option<&Tag>, Never> {
    let Ok(primary) = self.file_type.primary_tag_type();

    Ok(self.tags.iter().find(|tag| tag.tag_type == primary))
  }
}

#[cfg(feature = "file")]
pub fn read<R: Read + Seek>(reader: &mut R, named: &Path) -> Result<TaggedFile, FileParseError> {
  let Ok(format) = FileType::named(named);

  let file_type = format.ok_or(FileParseError::UnknownFormat)?;

  let read = match file_type {
    FileType::Aac => aac::read(reader),
    FileType::Flac => flac::read(reader),
    FileType::Mp4 => mp4::read(reader),
    FileType::Mpeg => mpeg::read(reader),
    FileType::Opus => ogg::read_opus(reader),
    FileType::Vorbis => ogg::read_vorbis(reader),
    FileType::Wav => wave::read(reader),
  };

  read_file_type(file_type, read)
}

#[cfg(feature = "file")]
fn read_file_type(
  file_type: FileType,
  read: Result<Contents, crate::fault::ParseError>,
) -> Result<TaggedFile, FileParseError> {
  match read {
    Ok(Contents { duration, tags }) => Ok(TaggedFile {
      file_type,
      duration,
      tags,
    }),
    Err(fault) => {
      let Ok(fault_2) = fault.of(file_type);

      Err(fault_2)
    }
  }
}
