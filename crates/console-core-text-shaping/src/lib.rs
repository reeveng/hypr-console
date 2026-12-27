/*!
A complete [harfbuzz](https://github.com/harfbuzz/harfbuzz) shaping algorithm port to Rust.
*/

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

mod hb;

#[cfg(feature = "std")]
pub(crate) type U32Set = console_core_integer_sets::U32Set;
#[cfg(not(feature = "std"))]
mod digest_u32_set;
#[cfg(not(feature = "std"))]
pub(crate) type U32Set = digest_u32_set::DigestU32Set;

pub use console_core_font_reading::{
  FontRef,
  types::{GlyphId, Tag},
};

#[cfg(feature = "experimental_font_api")]
pub use hb::face::shape;

#[doc = " Font related types."]
pub mod font {
  pub use crate::hb::face::{
    AdvanceWidthBatch, BuiltinFontFuncs, FontFuncs, RawAdvanceWidthBatch,
  };

  #[cfg(feature = "experimental_font_api")]
  pub use console_core_font_reading::model::*;

  #[cfg(not(feature = "experimental_font_api"))]
  pub(crate) use console_core_font_reading::model::*;
}

pub use hb::buffer::{
  BufferLimit, BufferState, GlyphBuffer, GlyphFlags, GlyphInfo, GlyphPosition, UnicodeBuffer,
};
pub use hb::common::{Direction, Feature, Language, Script, Variation, script};
pub use hb::face::{
  GlyphExtents, ShapeOptions, Shaper, ShaperBuilder, ShaperData, ShaperInstance,
};

pub use hb::ot_shape_plan::{ShapePlan, ShapePlanKey};

#[doc = " Type alias for a normalized variation coordinate."]
pub type NormalizedCoord = console_core_font_reading::types::F2Dot14;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "bitflags generates the flag accessors and fixes their return types"
  )
)]
mod buffer_flags {
  bitflags::bitflags! {
      #[doc = " Flags for buffers."]
      #[derive(Default, Debug, Clone, Copy)]
      pub struct BufferFlags: u32 {
          #[doc = " Indicates that special handling of the beginning of text paragraph can be applied to this buffer. Should usually be set, unless you are passing to the buffer only part of the text without the full context."]
          const BEGINNING_OF_TEXT             = 0x0000_0001;
          #[doc = " Indicates that special handling of the end of text paragraph can be applied to this buffer, similar to [`BufferFlags::BEGINNING_OF_TEXT`]."]
          const END_OF_TEXT                   = 0x0000_0002;
          #[doc = " Indicates that characters with `Default_Ignorable` Unicode property should use the corresponding glyph from the font, instead of hiding them (done by replacing them with the space glyph and zeroing the advance width.) This flag takes precedence over [`BufferFlags::REMOVE_DEFAULT_IGNORABLES`]."]
          const PRESERVE_DEFAULT_IGNORABLES   = 0x0000_0004;
          #[doc = " Indicates that characters with `Default_Ignorable` Unicode property should be removed from glyph string instead of hiding them (done by replacing them with the space glyph and zeroing the advance width.) [`BufferFlags::PRESERVE_DEFAULT_IGNORABLES`] takes precedence over this flag."]
          const REMOVE_DEFAULT_IGNORABLES     = 0x0000_0008;
          #[doc = " Indicates that a dotted circle should not be inserted in the rendering of incorrect character sequences (such as `<0905 093E>`)."]
          const DO_NOT_INSERT_DOTTED_CIRCLE   = 0x0000_0010;
          #[doc = " Indicates that the shape() call and its variants should perform various verification processes on the results of the shaping operation on the buffer. If the verification fails, then either a buffer message is sent, if a message handler is installed on the buffer, or a message is written to standard error. In either case, the shaping result might be modified to show the failed output."]
          const VERIFY                        = 0x0000_0020;
          #[doc = " Indicates that the `UNSAFE_TO_CONCAT` glyph-flag should be produced by the shaper. By default it will not be produced since it incurs a cost."]
          const PRODUCE_UNSAFE_TO_CONCAT      = 0x0000_0040;
          #[doc = " Indicates that the `SAFE_TO_INSERT_TATWEEL` glyph-flag should be produced by the shaper. By default it will not be produced."]
          const PRODUCE_SAFE_TO_INSERT_TATWEEL      = 0x0000_0080;
          #[doc = " All currently defined flags"]
          const DEFINED = 0x0000_00FF;
      }
  }
}

pub use buffer_flags::BufferFlags;

impl BufferFlags {
  pub(crate) fn includes(
    &self,
    required: Self,
  ) -> Result<explicit_answers::Membership, console_core_never::Never> {
    use console_core_computer_concepts::BitMask;

    BitMask(self.bits()).contains(BitMask(required.bits()))
  }
}

#[doc = " A cluster level."]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BufferClusterLevel {
  #[doc = " Groups glyphs by grapheme and keeps cluster values monotone."]
  MonotoneGraphemes,
  #[doc = " Starts from individual characters and keeps cluster values monotone."]
  MonotoneCharacters,
  #[doc = " Starts from individual characters and permits reordering of cluster values."]
  Characters,
  #[doc = " Groups glyphs by grapheme and permits reordering of cluster values."]
  Graphemes,
}

impl BufferClusterLevel {
  #[inline]
  #[must_use]
  fn new(level: u32) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match level {
      0 => Self::MonotoneGraphemes,
      1 => Self::MonotoneCharacters,
      2 => Self::Characters,
      3 => Self::Graphemes,
      _ => Self::MonotoneGraphemes,
    })
  }

  #[inline]
  #[must_use]
  fn is_monotone(
    self,
  ) -> core::result::Result<crate::explicit_answers::MonotoneClass, console_core_never::Never> {
    Ok(crate::explicit_answers::MonotoneClass::from(matches!(
      self,
      Self::MonotoneGraphemes | Self::MonotoneCharacters
    )))
  }

  #[inline]
  #[must_use]
  fn is_graphemes(
    self,
  ) -> core::result::Result<crate::explicit_answers::GraphemesClass, console_core_never::Never>
  {
    Ok(crate::explicit_answers::GraphemesClass::from(matches!(
      self,
      Self::MonotoneGraphemes | Self::Graphemes
    )))
  }

  #[inline]
  #[must_use]
  fn _is_characters(
    self,
  ) -> core::result::Result<crate::explicit_answers::ClusterUnit, console_core_never::Never> {
    Ok(crate::explicit_answers::ClusterUnit::from(matches!(
      self,
      Self::MonotoneCharacters | Self::Characters
    )))
  }
}

impl Default for BufferClusterLevel {
  #[inline]
  fn default() -> Self {
    BufferClusterLevel::MonotoneGraphemes
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "bitflags generates the flag accessors and fixes their return types"
  )
)]
mod serialize_flags {
  bitflags::bitflags! {
      #[doc = " Flags used for serialization with a `BufferSerializer`."]
      #[derive(Default)]
      pub struct SerializeFlags: u8 {
          #[doc = " Do not serialize glyph cluster."]
          const NO_CLUSTERS       = 0b0000_0001;
          #[doc = " Do not serialize glyph position information."]
          const NO_POSITIONS      = 0b0000_0010;
          #[doc = " Do no serialize glyph name."]
          const NO_GLYPH_NAMES    = 0b0000_0100;
          #[doc = " Serialize glyph extents."]
          const GLYPH_EXTENTS     = 0b0000_1000;
          #[doc = " Serialize glyph flags."]
          const GLYPH_FLAGS       = 0b0001_0000;
          #[doc = " Do not serialize glyph advances, glyph offsets will reflect absolute"]
          #[doc = " glyph positions."]
          const NO_ADVANCES       = 0b0010_0000;
          #[doc = " All currently defined flags."]
          const DEFINED = 0b0011_1111;
      }
  }
}

pub use serialize_flags::SerializeFlags;

impl SerializeFlags {
  pub(crate) fn includes(
    &self,
    required: Self,
  ) -> Result<explicit_answers::Membership, console_core_never::Never> {
    use console_core_computer_concepts::BitMask;

    BitMask(self.bits()).contains(BitMask(required.bits()))
  }
}

pub mod arguments;
pub mod explicit_answers;
