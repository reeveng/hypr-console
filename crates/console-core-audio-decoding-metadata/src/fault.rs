//! What reading a file and writing one can fail with.
//!
//! A file is read or it is not, and a caller that shows the fault shows one
//! sentence naming the format, so `Display` says only that much and the cause
//! is what `source` hands on: the read that ran short, or the part of the file
//! that made no sense. Inside the crate a reader answers `ParseError`, which
//! has no format yet, and `read` puts the format on it once, where the format
//! was chosen.

use std::error::Error;
use std::fmt;

use crate::FileType;

#[derive(Debug)]
pub enum FileParseError {
  UnknownFormat,
  Open(std::io::Error),
  Read(FileType, std::io::Error),
  Parse(FileType, Malformed),
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Malformed {
    Short => "a part of the file ends before the size it gives itself",
    Signature => "the file does not begin the way its format says it must",
    NoAudio => "the file holds no audio this format describes",
    Properties => "the audio is described with values the format does not allow",
    TagVersion => "the tag is written in a version nothing reads",
    TagSize => "a size in the file does not fit the file",
    Frame => "a frame of the tag cannot be read",
    Encoding => "a frame names a text encoding there is not",
    Text => "a text is not written in the encoding it names",
    Timestamp => "a date in the tag is not a date",
    Picture => "a picture is in a format the tag does not allow",
    Item => "an item of the tag has a key or a kind the format does not allow",
    Atom => "an atom of the file is not the size it says",
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEncodingError {
  NotWave,
  SizeMismatch,
  TooLarge,
  Timestamp,
}

#[derive(Debug)]
pub(crate) enum ParseError {
  Read(std::io::Error),
  Parse(Malformed),
}

impl ParseError {
  pub(crate) fn of(self, format: FileType) -> Result<FileParseError, console_core_never::Never> {
    Ok(match self {
      ParseError::Read(fault) => FileParseError::Read(format, fault),
      ParseError::Parse(malformed) => FileParseError::Parse(format, malformed),
    })
  }
}

impl From<std::io::Error> for ParseError {
  fn from(fault: std::io::Error) -> ParseError {
    ParseError::Read(fault)
  }
}

impl From<Malformed> for ParseError {
  fn from(malformed: Malformed) -> ParseError {
    ParseError::Parse(malformed)
  }
}

impl From<console_core_ogg_pages::PageError> for ParseError {
  fn from(fault: console_core_ogg_pages::PageError) -> ParseError {
    match fault {
      console_core_ogg_pages::PageError::Io(fault_2) => ParseError::Read(fault_2),
      console_core_ogg_pages::PageError::MissingCapturePattern
      | console_core_ogg_pages::PageError::UnknownVersion
      | console_core_ogg_pages::PageError::NoSegments
      | console_core_ogg_pages::PageError::TooFewPackets
      | console_core_ogg_pages::PageError::NoSuchPacket => {
        ParseError::Parse(Malformed::Signature)
      }
    }
  }
}

impl fmt::Display for FileParseError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      FileParseError::UnknownFormat | FileParseError::Open(_) => {
        write!(to, "failed to parse file")
      }
      FileParseError::Read(format, _fault) => write!(to, "failed to parse {format:?} file"),
      FileParseError::Parse(format, _malformed) => write!(to, "failed to parse {format:?} file"),
    }
  }
}

impl Error for FileParseError {
  fn source(&self) -> Option<&(dyn Error + 'static)> {
    match self {
      FileParseError::UnknownFormat => None,
      FileParseError::Open(fault) => Some(fault),
      FileParseError::Read(_format, fault) => Some(fault),
      FileParseError::Parse(_format, malformed) => Some(malformed),
    }
  }
}

impl Error for Malformed {}

impl fmt::Display for FileEncodingError {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      FileEncodingError::NotWave
      | FileEncodingError::SizeMismatch
      | FileEncodingError::TooLarge
      | FileEncodingError::Timestamp => write!(to, "failed to write Wav file"),
    }
  }
}

impl Error for FileEncodingError {}
