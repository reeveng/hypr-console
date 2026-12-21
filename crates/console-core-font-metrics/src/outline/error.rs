//! Error types associated with outlines.

use console_core_font_reading::types::GlyphId;
use core::fmt;

pub use console_core_font_reading::ReadError;
use console_core_font_reading::ps;

pub use super::glyf::HintError;
pub use super::path::ToPathError;

#[doc = " Errors that may occur when drawing glyphs."]
#[derive(Clone, Debug)]
pub enum DrawError {
  #[doc = " No viable sources were available."]
  NoSources,
  #[doc = " The requested glyph was not present in the font."]
  GlyphNotFound(GlyphId),
  #[doc = " Exceeded memory limits when loading a glyph."]
  InsufficientMemory,
  #[doc = " Exceeded a recursion limit when loading a glyph."]
  RecursionLimitExceeded(GlyphId),
  #[doc = " Glyph outline contains too many points."]
  TooManyPoints(GlyphId),
  #[doc = " Error occurred during hinting."]
  HintingFailed(HintError),
  #[doc = " An anchor point had invalid indices."]
  InvalidAnchorPoint(GlyphId, u16),
  #[doc = " Error occurred while loading a PostScript (CFF/CFF2) glyph."]
  PostScript(ps::error::Error),
  #[doc = " Conversion from outline to path failed."]
  ToPath(ToPathError),
  #[doc = " Error occurred when reading font data."]
  Read(ReadError),
  #[doc = " HarfBuzz style drawing with hints is not supported"]
  HarfBuzzHintingUnsupported,
}

impl From<HintError> for DrawError {
  fn from(value: HintError) -> Self {
    Self::HintingFailed(value)
  }
}

impl From<ToPathError> for DrawError {
  fn from(e: ToPathError) -> Self {
    Self::ToPath(e)
  }
}

impl From<ReadError> for DrawError {
  fn from(e: ReadError) -> Self {
    Self::Read(e)
  }
}

impl From<ps::error::Error> for DrawError {
  fn from(value: ps::error::Error) -> Self {
    Self::PostScript(value)
  }
}

impl fmt::Display for DrawError {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self {
      Self::NoSources => write!(f, "No glyph sources are available for the given font"),
      Self::GlyphNotFound(gid) => write!(f, "Glyph {gid} was not found in the given font"),
      Self::InsufficientMemory => write!(f, "exceeded memory limits"),
      Self::RecursionLimitExceeded(gid) => write!(
        f,
        "Recursion limit ({}) exceeded when loading composite component {gid}",
        super::GLYF_COMPOSITE_RECURSION_LIMIT,
      ),
      Self::TooManyPoints(gid) => write!(f, "Glyph {gid} contains more than 64k points"),
      Self::HintingFailed(e) => write!(f, "{e}"),
      Self::InvalidAnchorPoint(gid, index) => write!(
        f,
        "Invalid anchor point index ({index}) for composite glyph {gid}",
      ),
      Self::PostScript(e) => write!(f, "{e}"),
      Self::ToPath(e) => write!(f, "{e}"),
      Self::Read(e) => write!(f, "{e}"),
      Self::HarfBuzzHintingUnsupported => write!(
        f,
        "HarfBuzz style paths with hinting is not (yet?) supported"
      ),
    }
  }
}

#[cfg(feature = "std")]
impl core::error::Error for DrawError {}
