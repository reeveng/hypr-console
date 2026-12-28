//! Error types associated with outlines.

use console_core_font_reading::types::GlyphId;

pub use console_core_font_reading::ReadError;
use console_core_font_reading::ps;

pub use super::glyf::HintError;
pub use super::path::ToPathError;

console_core_failures::failure! {
  #[doc = " Errors that may occur when drawing glyphs."]
  #[derive(Clone, Debug)]
  pub enum DrawError {
    #[doc = " No viable sources were available."]
    NoSources => "No glyph sources are available for the given font",
    #[doc = " The requested glyph was not present in the font."]
    GlyphNotFound(gid: GlyphId) => "Glyph {gid} was not found in the given font",
    #[doc = " Exceeded memory limits when loading a glyph."]
    InsufficientMemory => "exceeded memory limits",
    #[doc = " Exceeded a recursion limit when loading a glyph."]
    RecursionLimitExceeded(gid: GlyphId) =>
      ("Recursion limit ({}) exceeded when loading composite component {gid}", super::GLYF_COMPOSITE_RECURSION_LIMIT),
    #[doc = " Glyph outline contains too many points."]
    TooManyPoints(gid: GlyphId) => "Glyph {gid} contains more than 64k points",
    #[doc = " Error occurred during hinting."]
    HintingFailed(e: HintError) => "{e}",
    #[doc = " An anchor point had invalid indices."]
    InvalidAnchorPoint(gid: GlyphId, index: u16) =>
      "Invalid anchor point index ({index}) for composite glyph {gid}",
    #[doc = " Error occurred while loading a PostScript (CFF/CFF2) glyph."]
    PostScript(e: ps::error::Error) => "{e}",
    #[doc = " Conversion from outline to path failed."]
    ToPath(e: ToPathError) => "{e}",
    #[doc = " Error occurred when reading font data."]
    Read(e: ReadError) => "{e}",
    #[doc = " HarfBuzz style drawing with hints is not supported"]
    HarfBuzzHintingUnsupported =>
      "HarfBuzz style paths with hinting is not (yet?) supported",
  }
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

#[cfg(feature = "std")]
impl core::error::Error for DrawError {}
