use crate::explicit_answers::{
  Alternatives, BreakSafety, ConcatSafety, Flag, GlyphInterval, GlyphSource, GraphemesClass,
  LowerBound, Membership, MonotoneClass, Overlap, PatternMatch, Requirements, TatweelSafety,
  UpperBound,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::hb_mask_t;
use super::unicode::CharExt;
use crate::U32Set;
use crate::hb::face::BasicFontMetrics;
use crate::hb::glyph_metrics::GlyphMetrics;
use crate::hb::glyph_names::GlyphNames;
use crate::hb::set_digest::hb_set_digest_t;
use crate::hb::tables::TableRanges;
use crate::hb::unicode::Codepoint;
use crate::{
  BufferClusterLevel, BufferFlags, Direction, Language, Script, SerializeFlags, script,
};
use alloc::{string::String, vec::Vec};
use console_core_font_reading::types::{F2Dot14, GlyphId, GlyphId16};
use core::cmp::min;
use core::convert::TryFrom;

#[doc = " Holds the positions of the glyph in both horizontal and vertical directions."]
#[doc = ""]
#[doc = " All positions are relative to the current point."]
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GlyphPosition {
  #[doc = " How much the line advances after drawing this glyph when setting text in"]
  #[doc = " horizontal direction."]
  pub x_advance: i32,
  #[doc = " How much the line advances after drawing this glyph when setting text in"]
  #[doc = " vertical direction."]
  pub y_advance: i32,
  #[doc = " How much the glyph moves on the X-axis before drawing it, this should"]
  #[doc = " not affect how much the line advances."]
  pub x_offset: i32,
  #[doc = " How much the glyph moves on the Y-axis before drawing it, this should"]
  #[doc = " not affect how much the line advances."]
  pub y_offset: i32,
  pub(crate) var: u32,
}

impl GlyphPosition {
  #[inline]
  #[must_use]
  pub(crate) fn attach_chain(&self) -> core::result::Result<i16, Never> {
    let v: &[i16; 2] = bytemuck::cast_ref(&self.var);

    Ok(match v {
      &[_explicit_element, ..] => _explicit_element,
    })
  }

  #[inline]
  pub(crate) fn set_attach_chain(&mut self, n: i16) -> core::result::Result<(), Never> {
    let v: &mut [i16; 2] = bytemuck::cast_mut(&mut self.var);
    *{
      let [_explicit_part, ..] = &mut *v;
      _explicit_part
    } = n;

    Ok(())
  }

  #[inline]
  #[must_use]
  pub(crate) fn attach_type(&self) -> core::result::Result<u8, Never> {
    let v: &[u8; 4] = bytemuck::cast_ref(&self.var);

    Ok(match v {
      &[_, _, _explicit_element, ..] => _explicit_element,
    })
  }

  #[inline]
  pub(crate) fn set_attach_type(&mut self, n: u8) -> core::result::Result<(), Never> {
    let v: &mut [u8; 4] = bytemuck::cast_mut(&mut self.var);
    *{
      let [_, _, _explicit_part, ..] = &mut *v;
      _explicit_part
    } = n;

    Ok(())
  }
}

#[doc = " A glyph info."]
#[doc = ""]
#[doc = " Structure that holds information about the glyphs and their relation to"]
#[doc = " input text."]
#[doc = ""]
#[doc = " HarfBuzz calls this `hb_glyph_info_t`. See the [documentation](https://harfbuzz.github.io/harfbuzz-hb-buffer.html#hb-glyph-info-t)"]
#[doc = " and [source](https://github.com/harfbuzz/harfbuzz/blob/368598b5bd9c37a15cb0fd5438b8e617e254609b/src/hb-buffer.h#L62)."]
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GlyphInfo {
  #[doc = " A selected glyph."]
  #[doc = ""]
  #[doc = " Guarantee to be <= `u16::MAX`."]
  pub glyph_id: u32,
  pub(crate) mask: hb_mask_t,
  #[doc = " An index to the start of the grapheme cluster in the original string."]
  #[doc = ""]
  #[doc = " [Read more on clusters](https://harfbuzz.github.io/clusters.html)."]
  pub cluster: u32,
  pub(crate) layout: LayoutSlots,
  pub(crate) unicode_props: u16,
  pub(crate) shaper_category: u8,
  pub(crate) shaper_auxiliary: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct LayoutSlots {
  pub(crate) glyph_props: u16,
  pub(crate) lig_props: u8,
  pub(crate) syllable: u8,
}

pub(crate) struct GlyphStorage(pub(crate) u8);

#[doc = " Flags that describe the properties of a glyph."]
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct GlyphFlags(pub(crate) u32);

impl GlyphFlags {
  #[doc = " Indicates that if input text is broken at the beginning of the cluster this glyph"]
  #[doc = " is part of, then both sides need to be re-shaped, as the result might be different."]
  #[doc = ""]
  #[doc = " On the flip side, it means that when this flag is not present,"]
  #[doc = " then it's safe to break the glyph-run at the beginning of this cluster,"]
  #[doc = " and the two sides represent the exact same result one would get if breaking input text"]
  #[doc = " at the beginning of this cluster and shaping the two sides separately."]
  #[doc = " This can be used to optimize paragraph layout, by avoiding re-shaping of each line"]
  #[doc = " after line-breaking, or limiting the reshaping to a small piece around"]
  #[doc = " the breaking point only."]
  pub const UNSAFE_TO_BREAK: Self = Self(0x0000_0001);

  #[doc = " Indicates that if input text is changed on one side of the beginning of the cluster"]
  #[doc = " this glyph is part of, then the shaping results for the other side might change."]
  #[doc = " Note that the absence of this flag will NOT by itself mean that it IS safe to concat"]
  #[doc = " text. Only two pieces of text both of which clear of this flag can be concatenated"]
  #[doc = " safely."]
  #[doc = ""]
  #[doc = " This can be used to optimize paragraph layout, by avoiding re-shaping of each line after"]
  #[doc = " line-breaking, by limiting the reshaping to a small piece around the breaking position"]
  #[doc = " only, even if the breaking position carries the unsafe-to-break flag or when hyphenation"]
  #[doc = " or other text transformation happens at line-break position, in the following way:"]
  #[doc = " 1. Iterate back from the line-break position until the first cluster start position"]
  #[doc = "    that is NOT unsafe-to-concat."]
  #[doc = " 2. Shape the segment from there till the end of line."]
  #[doc = " 3. Check whether the resulting glyph-run also is clear of the unsafe-to-concat at its"]
  #[doc = "    start-of-text position; if it is, just splice it into place and the line is shaped;"]
  #[doc = "    If not, move on to a position further back that is clear of unsafe-to-concat and retry"]
  #[doc = "    from there, and repeat."]
  #[doc = ""]
  #[doc = " At the start of next line a similar algorithm can be implemented. That is:"]
  #[doc = " 1. Iterate forward from the line-break position until the first cluster start position that is"]
  #[doc = "    NOT unsafe-to-concat."]
  #[doc = " 2. Shape the segment from beginning of the line to that position."]
  #[doc = " 3. Check whether the resulting glyph-run also is clear of the unsafe-to-concat at its end-of-text"]
  #[doc = "    position; if it is, just splice it into place and the beginning is shaped; If not, move on to a"]
  #[doc = "    position further forward that is clear of unsafe-to-concat and retry up to there, and repeat. A"]
  #[doc = "    slight complication will arise in the implementation of the algorithm above, because while our"]
  #[doc = "    buffer API has a way to return flags for position corresponding to start-of-text, there is currently"]
  #[doc = "    no position corresponding to end-of-text. This limitation can be alleviated by shaping more text"]
  #[doc = "    than needed and looking for unsafe-to-concat flag within text clusters. The unsafe-to-break flag will"]
  #[doc = "    always imply this flag. To use this flag, you must enable the buffer flag [`BufferFlags::PRODUCE_UNSAFE_TO_CONCAT`]"]
  #[doc = "    during shaping, otherwise the buffer flag will not be reliably produced."]
  pub const UNSAFE_TO_CONCAT: Self = Self(0x0000_0002);

  #[doc = " In scripts that use elongation (Arabic, Mongolian, Syriac, etc.), this flag signifies that it is"]
  #[doc = " safe to insert a U+0640 TATWEEL character before this cluster for elongation. This flag does not"]
  #[doc = " determine the script-specific elongation places, but only when it is safe to do the elongation"]
  #[doc = " without interrupting text shaping."]
  pub const SAFE_TO_INSERT_TATWEEL: Self = Self(0x0000_0004);

  #[doc = " All the currently defined flags."]
  pub const ALL: Self = Self(Self::DEFINED_BITS);

  pub(crate) const DEFINED_BITS: u32 = 0x0000_0007;

  #[doc = " Creates a `GlyphFlags` from the given bits, ignoring any bits that are not defined."]
  #[must_use]
  pub const fn from_bits_truncate(bits: u32) -> core::result::Result<Self, Never> {
    Ok(Self(bits & Self::DEFINED_BITS))
  }

  #[doc = " Returns the underlying flag bits."]
  #[inline(always)]
  #[must_use]
  pub const fn to_bits(self) -> core::result::Result<u32, Never> {
    Ok(self.0)
  }

  #[doc = " Indicates that if input text is broken at the beginning of the cluster this glyph"]
  #[doc = " is part of, then both sides need to be re-shaped, as the result might be different."]
  #[doc = ""]
  #[doc = " See [Self::UNSAFE_TO_BREAK] for more details."]
  #[inline(always)]
  #[must_use]
  pub const fn is_unsafe_to_break(self) -> core::result::Result<BreakSafety, Never> {
    let Ok(intersects) = self.intersects(Self::UNSAFE_TO_BREAK);

    Ok(match intersects {
      Overlap::Overlapping => BreakSafety::Unsafe,
      Overlap::Disjoint => BreakSafety::Safe,
    })
  }

  #[doc = " Indicates that if input text is changed on one side of the beginning of the cluster"]
  #[doc = " this glyph is part of, then the shaping results for the other side might change."]
  #[doc = ""]
  #[doc = " See [Self::UNSAFE_TO_CONCAT] for more details."]
  #[inline(always)]
  #[must_use]
  pub const fn is_unsafe_to_concat(self) -> core::result::Result<ConcatSafety, Never> {
    let Ok(intersects) = self.intersects(Self::UNSAFE_TO_CONCAT);

    Ok(match intersects {
      Overlap::Overlapping => ConcatSafety::Unsafe,
      Overlap::Disjoint => ConcatSafety::Safe,
    })
  }

  #[doc = " In scripts that use elongation (Arabic, Mongolian, Syriac, etc.), this flag signifies that it is"]
  #[doc = " safe to insert a U+0640 TATWEEL character before this cluster for elongation."]
  #[doc = ""]
  #[doc = " See [Self::SAFE_TO_INSERT_TATWEEL] for more details."]
  #[inline(always)]
  #[must_use]
  pub const fn is_safe_to_insert_tatweel(self) -> core::result::Result<TatweelSafety, Never> {
    let Ok(intersects) = self.intersects(Self::SAFE_TO_INSERT_TATWEEL);

    Ok(match intersects {
      Overlap::Overlapping => TatweelSafety::Safe,
      Overlap::Disjoint => TatweelSafety::Unsafe,
    })
  }

  #[doc = " Returns `true` if all of the flags in `other` are contained within `self`."]
  #[inline(always)]
  #[must_use]
  pub const fn contains(self, other: Self) -> core::result::Result<Membership, Never> {
    use console_core_computer_concepts::BitMask;

    BitMask(self.0).contains(BitMask(other.0))
  }

  #[doc = " Returns `true` if any of the flags in `other` are contained within `self`."]
  #[inline(always)]
  #[must_use]
  pub const fn intersects(self, other: Self) -> core::result::Result<Overlap, Never> {
    Ok(match self.0 & other.0 {
      0 => Overlap::Disjoint,
      _ => Overlap::Overlapping,
    })
  }
}

impl core::ops::BitOr for GlyphFlags {
  type Output = Self;

  #[inline(always)]
  fn bitor(self, rhs: Self) -> Self::Output {
    Self(self.0 | rhs.0)
  }
}

impl core::ops::BitOrAssign for GlyphFlags {
  #[inline(always)]
  fn bitor_assign(&mut self, rhs: Self) {
    self.0 |= rhs.0;
  }
}

impl core::ops::BitAnd for GlyphFlags {
  type Output = Self;

  #[inline(always)]
  fn bitand(self, rhs: Self) -> Self::Output {
    Self(self.0 & rhs.0)
  }
}

impl core::ops::BitAndAssign for GlyphFlags {
  #[inline(always)]
  fn bitand_assign(&mut self, rhs: Self) {
    self.0 &= rhs.0;
  }
}

impl core::ops::Not for GlyphFlags {
  type Output = Self;

  #[inline(always)]
  fn not(self) -> Self::Output {
    Self(!self.0 & Self::DEFINED_BITS)
  }
}

impl GlyphInfo {
  #[doc = " Returns the flags for this glyph."]
  #[inline(always)]
  #[must_use]
  pub const fn flags(&self) -> core::result::Result<GlyphFlags, Never> {
    Ok(GlyphFlags(self.mask))
  }

  #[doc = " Indicates that if input text is broken at the beginning of the cluster this glyph"]
  #[doc = " is part of, then both sides need to be re-shaped, as the result might be different."]
  #[doc = ""]
  #[doc = " On the flip side, it means that when this flag is not present,"]
  #[doc = " then it's safe to break the glyph-run at the beginning of this cluster,"]
  #[doc = " and the two sides represent the exact same result one would get if breaking input text"]
  #[doc = " at the beginning of this cluster and shaping the two sides separately."]
  #[doc = " This can be used to optimize paragraph layout, by avoiding re-shaping of each line"]
  #[doc = " after line-breaking, or limiting the reshaping to a small piece around"]
  #[doc = " the breaking point only."]
  #[inline(always)]
  #[must_use]
  pub fn unsafe_to_break(&self) -> core::result::Result<BreakSafety, Never> {
    let Ok(is_unsafe_to_break) = ({
      let Ok(explicit_value) = self.flags();
      explicit_value
    })
    .is_unsafe_to_break();

    Ok(BreakSafety::from(matches!(
      is_unsafe_to_break,
      BreakSafety::Unsafe
    )))
  }

  #[doc = " Indicates that if input text is changed on one side of the beginning of the cluster"]
  #[doc = " this glyph is part of, then the shaping results for the other side might change."]
  #[doc = " Note that the absence of this flag will NOT by itself mean that it IS safe to concat"]
  #[doc = " text. Only two pieces of text both of which clear of this flag can be concatenated"]
  #[doc = " safely."]
  #[doc = ""]
  #[doc = " This can be used to optimize paragraph layout, by avoiding re-shaping of each line after"]
  #[doc = " line-breaking, by limiting the reshaping to a small piece around the breaking position"]
  #[doc = " only, even if the breaking position carries the unsafe-to-break flag or when hyphenation"]
  #[doc = " or other text transformation happens at line-break position, in the following way:"]
  #[doc = " 1. Iterate back from the line-break position until the first cluster start position"]
  #[doc = "    that is NOT unsafe-to-concat."]
  #[doc = " 2. Shape the segment from there till the end of line."]
  #[doc = " 3. Check whether the resulting glyph-run also is clear of the unsafe-to-concat at its"]
  #[doc = "    start-of-text position; if it is, just splice it into place and the line is shaped;"]
  #[doc = "    If not, move on to a position further back that is clear of unsafe-to-concat and retry"]
  #[doc = "    from there, and repeat."]
  #[doc = ""]
  #[doc = " At the start of next line a similar algorithm can be implemented. That is:"]
  #[doc = " 1. Iterate forward from the line-break position until the first cluster start position that is"]
  #[doc = "    NOT unsafe-to-concat."]
  #[doc = " 2. Shape the segment from beginning of the line to that position."]
  #[doc = " 3. Check whether the resulting glyph-run also is clear of the unsafe-to-concat at its end-of-text"]
  #[doc = "    position; if it is, just splice it into place and the beginning is shaped; If not, move on to a"]
  #[doc = "    position further forward that is clear of unsafe-to-concat and retry up to there, and repeat. A"]
  #[doc = "    slight complication will arise in the implementation of the algorithm above, because while our"]
  #[doc = "    buffer API has a way to return flags for position corresponding to start-of-text, there is currently"]
  #[doc = "    no position corresponding to end-of-text. This limitation can be alleviated by shaping more text"]
  #[doc = "    than needed and looking for unsafe-to-concat flag within text clusters. The unsafe-to-break flag will"]
  #[doc = "    always imply this flag. To use this flag, you must enable the buffer flag [`BufferFlags::PRODUCE_UNSAFE_TO_CONCAT`]"]
  #[doc = "    during shaping, otherwise the buffer flag will not be reliably produced."]
  #[inline(always)]
  #[must_use]
  pub fn unsafe_to_concat(&self) -> core::result::Result<ConcatSafety, Never> {
    let Ok(is_unsafe_to_concat) = ({
      let Ok(explicit_value) = self.flags();
      explicit_value
    })
    .is_unsafe_to_concat();

    Ok(ConcatSafety::from(matches!(
      is_unsafe_to_concat,
      ConcatSafety::Unsafe
    )))
  }

  #[doc = " In scripts that use elongation (Arabic, Mongolian, Syriac, etc.), this flag signifies that it is"]
  #[doc = " safe to insert a U+0640 TATWEEL character before this cluster for elongation. This flag does not"]
  #[doc = " determine the script-specific elongation places, but only when it is safe to do the elongation"]
  #[doc = " without interrupting text shaping."]
  #[inline(always)]
  #[must_use]
  pub fn safe_to_insert_tatweel(&self) -> core::result::Result<TatweelSafety, Never> {
    let Ok(is_safe_to_insert_tatweel) = ({
      let Ok(explicit_value) = self.flags();
      explicit_value
    })
    .is_safe_to_insert_tatweel();

    Ok(TatweelSafety::from(matches!(
      is_safe_to_insert_tatweel,
      TatweelSafety::Safe
    )))
  }

  #[must_use]
  pub(crate) fn as_codepoint(&self) -> core::result::Result<Codepoint, Never> {
    Ok(self.glyph_id)
  }

  #[inline]
  #[must_use]
  pub(crate) fn as_glyph(&self) -> core::result::Result<GlyphId, Never> {
    let Ok(value) = GlyphId::new(self.glyph_id);

    Ok(value)
  }

  #[inline]
  #[must_use]
  pub(crate) fn as_gid16(&self) -> core::result::Result<Option<GlyphId16>, Never> {
    let gid: u16 = match match self.glyph_id.try_into() {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_outside_integer_range) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(
      <::console_core_font_reading::types::GlyphId16 as ::core::convert::From<u16>>::from(gid),
    ))
  }

  pub(crate) fn init_unicode_props(
    &mut self,
    scratch_flags: &mut hb_buffer_scratch_flags_t,
  ) -> core::result::Result<(), Never> {
    let Ok(u) = self.as_codepoint();
    let gc = u.general_category();
    let Ok(mut props) = console_core_number_conversion::wrapped::<_, u16>(gc.0);

    match crate::explicit_answers::Minimum::from(u >= 0x80) {
      crate::explicit_answers::Minimum::Reached => {
        let Ok(()) = Self::init_unicode_props_for_reached(scratch_flags, u, &mut props);

        let Ok(is_mark) = gc.is_mark();

        match is_mark {
          crate::explicit_answers::MarkClass::Mark => {
            *scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_CONTINUATIONS;
            props |= UnicodeProps::CONTINUATION.bits();
            let Ok(modified_combining_class_u16) =
              console_core_number_conversion::wrapped::<_, u16>(u.modified_combining_class());
            props |= u16::wrapping_shl(modified_combining_class_u16, 8_u32);
          }
          crate::explicit_answers::MarkClass::Other => {}
        }
      }
      crate::explicit_answers::Minimum::NotReached => {}
    }

    self.unicode_props = props;

    Ok(())
  }

  fn init_unicode_props_for_reached(
    scratch_flags: &mut hb_buffer_scratch_flags_t,
    u: u32,
    props: &mut u16,
  ) -> Result<(), Never> {
    match Flag::from(
      u.is_default_ignorable() == crate::explicit_answers::DefaultHandling::Ignorable,
    ) {
      Flag::Set => {
        let Ok(bits) = ignorable_properties(u, scratch_flags);
        *props |= bits;
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  #[inline]
  pub(crate) fn unhide(&mut self) -> core::result::Result<(), Never> {
    let mut n = self.unicode_props;
    n &= !UnicodeProps::HIDDEN.bits();
    self.unicode_props = n;

    Ok(())
  }
}

pub type hb_buffer_cluster_level_t = u32;
pub const HB_BUFFER_CLUSTER_LEVEL_MONOTONE_GRAPHEMES: u32 = 0;
pub const HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS: u32 = 1;
pub const HB_BUFFER_CLUSTER_LEVEL_CHARACTERS: u32 = 2;
pub const HB_BUFFER_CLUSTER_LEVEL_GRAPHEMES: u32 = 3;
pub const HB_BUFFER_CLUSTER_LEVEL_DEFAULT: u32 = HB_BUFFER_CLUSTER_LEVEL_MONOTONE_GRAPHEMES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[doc = "Whether shaping can continue with this buffer."]
pub enum BufferState {
  #[doc = "The buffer can accept more shaping operations."]
  Ready,
  #[doc = "Shaping stopped before completing the buffer."]
  Failed(BufferLimit),
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  #[non_exhaustive]
  #[doc = "The condition that stopped shaping."]
  pub enum BufferLimit {
    #[doc = "The buffer reached its maximum length."]
    Length => "the shaping buffer length limit was exceeded",
    #[doc = "The shaping operation budget ran out."]
    Operations => "the shaping operation limit was exceeded",
    #[doc = "The lookup nesting depth reached its limit."]
    LookupNesting => "the shaping lookup nesting limit was exceeded",
    #[doc = "A shaping operation addressed a glyph outside the active buffer."]
    GlyphIndex => "a glyph index fell outside the shaping buffer",
    #[doc = "No shaping plan matches the font, script and direction of this buffer."]
    InvalidPlan => "the font or buffer is incompatible with the shaping plan",
    #[doc = "The shaping stage used glyph storage reserved for a different stage."]
    StorageConflict => "glyph storage is unavailable for this shaping stage",
  }
}

enum ContextSide {
  Before,
  After,
}

enum GlyphInput {
  Consume,
  Retain,
}

pub(crate) enum VariableAllocation {
  Allocated,
  Occupied,
}

impl core::error::Error for BufferLimit {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BufferStorage {
  Input,
  InPlaceOutput,
  SeparateOutput,
  Positions,
}

pub(crate) trait GlyphSlice<T> {
  fn glyph_record(&self, position: impl TryInto<u64>) -> Result<&T, BufferLimit>;

  fn glyph_record_mut(&mut self, position: impl TryInto<u64>) -> Result<&mut T, BufferLimit>;
}

impl<T> GlyphSlice<T> for [T] {
  fn glyph_record(&self, position: impl TryInto<u64>) -> Result<&T, BufferLimit> {
    self
      .font_record(position)
      .map_err(|_bounds| BufferLimit::GlyphIndex)
  }

  fn glyph_record_mut(&mut self, position: impl TryInto<u64>) -> Result<&mut T, BufferLimit> {
    self
      .font_record_mut(position)
      .map_err(|_bounds| BufferLimit::GlyphIndex)
  }
}

pub struct hb_buffer_t {
  pub flags: BufferFlags,
  pub cluster_level: hb_buffer_cluster_level_t,
  pub invisible: Option<GlyphId>,
  pub not_found_variation_selector: Option<u32>,

  pub direction: Direction,
  pub script: Option<Script>,
  pub language: Option<Language>,

  state: BufferState,
  pub(crate) storage: BufferStorage,

  pub idx: u64,
  pub len: u64,
  pub out_len: u64,

  pub info: Vec<GlyphInfo>,
  pub pos: Vec<GlyphPosition>,

  pub context: [[Codepoint; 5]; 2],
  pub context_len: [u64; 2],

  pub(crate) digest: hb_set_digest_t,
  pub(crate) glyph_set: U32Set,

  pub allocated_var_bits: u8,
  pub serial: u8,
  pub scratch_flags: hb_buffer_scratch_flags_t,
  #[doc = " Maximum allowed len."]
  pub max_len: u64,
  #[doc = " Maximum allowed operations."]
  pub max_ops: i32,
}

impl hb_buffer_t {
  pub const MAX_LEN_FACTOR: u64 = 256;
  pub const MAX_LEN_MIN: u64 = 65536;

  pub const MAX_LEN_DEFAULT: u64 = 0x3FFF_FFFF;

  pub const MAX_OPS_FACTOR: i32 = 4096;
  pub const MAX_OPS_MIN: i32 = 65536;

  pub const MAX_OPS_DEFAULT: i32 = 0x1FFF_FFFF;

  #[must_use]
  pub(crate) fn state(&self) -> core::result::Result<BufferState, Never> {
    Ok(self.state)
  }

  pub(crate) fn record_limit(&mut self, limit: BufferLimit) -> core::result::Result<(), Never> {
    match self.state {
      BufferState::Ready => self.state = BufferState::Failed(limit),
      BufferState::Failed(_) => {}
    };

    Ok(())
  }

  #[doc = " Creates a new `Buffer`."]
  #[must_use]
  pub fn new() -> core::result::Result<Self, Never> {
    Ok(hb_buffer_t {
      flags: BufferFlags::empty(),
      cluster_level: HB_BUFFER_CLUSTER_LEVEL_DEFAULT,
      invisible: None,
      scratch_flags: HB_BUFFER_SCRATCH_FLAG_DEFAULT,
      not_found_variation_selector: None,
      max_len: Self::MAX_LEN_DEFAULT,
      max_ops: Self::MAX_OPS_DEFAULT,
      direction: Direction::Invalid,
      script: None,
      language: None,
      state: BufferState::Ready,
      storage: BufferStorage::Input,
      idx: 0,
      len: 0,
      out_len: 0,
      info: Vec::new(),
      pos: Vec::new(),
      allocated_var_bits: 0,
      serial: 0,
      context: Default::default(),
      context_len: [0, 0],
      digest: ({
        let Ok(explicit_value) = hb_set_digest_t::new();
        explicit_value
      }),
      glyph_set: U32Set::default(),
    })
  }

  #[inline]
  pub fn allocate_var(
    &mut self,
    GlyphStorage(bits): GlyphStorage,
  ) -> core::result::Result<(), Never> {
    match Equality::from(self.allocated_var_bits & bits == 0) {
      Equality::Equal => {}
      Equality::Unequal => {
        return self.record_limit(BufferLimit::StorageConflict);
      }
    }

    self.allocated_var_bits |= bits;

    Ok(())
  }

  #[inline]
  pub fn try_allocate_var(
    &mut self,
    GlyphStorage(bits): GlyphStorage,
  ) -> core::result::Result<VariableAllocation, Never> {
    match Equality::from(self.allocated_var_bits & bits == 0) {
      Equality::Unequal => {
        return Ok(VariableAllocation::Occupied);
      }
      Equality::Equal => {}
    }

    self.allocated_var_bits |= bits;

    Ok(VariableAllocation::Allocated)
  }

  #[inline]
  pub fn deallocate_var(
    &mut self,
    GlyphStorage(bits): GlyphStorage,
  ) -> core::result::Result<(), Never> {
    match Equality::from(self.allocated_var_bits & bits == bits) {
      Equality::Equal => {}
      Equality::Unequal => {
        return self.record_limit(BufferLimit::StorageConflict);
      }
    }

    self.allocated_var_bits &= !bits;

    Ok(())
  }

  #[inline]
  pub fn assert_var(
    &mut self,
    GlyphStorage(bits): GlyphStorage,
  ) -> core::result::Result<(), Never> {
    match Equality::from(self.allocated_var_bits & bits == bits) {
      Equality::Equal => Ok(()),
      Equality::Unequal => self.record_limit(BufferLimit::StorageConflict),
    }
  }

  #[inline]
  pub fn info_slice_mut(&mut self) -> Result<&mut [GlyphInfo], BufferLimit> {
    let Ok(range) = console_core_number_conversion::indices_to(..self.len);
    self.info.get_mut(range).ok_or(BufferLimit::GlyphIndex)
  }

  #[inline]
  #[must_use]
  pub fn out_info(&self) -> core::result::Result<&[GlyphInfo], Never> {
    Ok(
      match Flag::from(matches!(self.storage, BufferStorage::SeparateOutput)) {
        Flag::Set => bytemuck::cast_slice(self.pos.as_slice()),
        Flag::Clear => &self.info,
      },
    )
  }

  #[inline]
  pub fn out_info_mut(&mut self) -> core::result::Result<&mut [GlyphInfo], Never> {
    Ok(
      match Flag::from(matches!(self.storage, BufferStorage::SeparateOutput)) {
        Flag::Set => bytemuck::cast_slice_mut(self.pos.as_mut_slice()),
        Flag::Clear => &mut self.info,
      },
    )
  }

  #[inline]
  fn set_out_info(&mut self, i: u64, info: GlyphInfo) -> core::result::Result<(), Never> {
    let Ok(output) = self.out_info_mut();

    match output.font_record_mut(i) {
      Ok(slot) => *slot = info,
      Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
    }

    Ok(())
  }

  #[inline]
  pub fn cur(&self, i: u64) -> Result<&GlyphInfo, BufferLimit> {
    let Ok(index) = console_core_number_conversion::index(self.idx.within_limits_add(i));
    self.info.get(index).ok_or(BufferLimit::GlyphIndex)
  }

  #[inline]
  pub fn cur_mut(&mut self, i: u64) -> Result<&mut GlyphInfo, BufferLimit> {
    let Ok(index) = console_core_number_conversion::index(self.idx.within_limits_add(i));
    self.info.get_mut(index).ok_or(BufferLimit::GlyphIndex)
  }

  #[inline]
  pub fn cur_pos_mut(&mut self) -> Result<&mut GlyphPosition, BufferLimit> {
    let Ok(index) = console_core_number_conversion::index(self.idx);
    self.pos.get_mut(index).ok_or(BufferLimit::GlyphIndex)
  }

  #[inline]
  pub fn prev(&self) -> Result<&GlyphInfo, BufferLimit> {
    let Ok(range) = console_core_number_conversion::indices_to(..self.out_len);
    let Ok(output) = self.out_info();
    output
      .get(range)
      .and_then(|glyphs| glyphs.last())
      .ok_or(BufferLimit::GlyphIndex)
  }

  #[inline]
  pub fn prev_mut(&mut self) -> Result<&mut GlyphInfo, BufferLimit> {
    let Ok(range) = console_core_number_conversion::indices_to(..self.out_len);
    let Ok(output) = self.out_info_mut();
    output
      .get_mut(range)
      .and_then(|glyphs| glyphs.last_mut())
      .ok_or(BufferLimit::GlyphIndex)
  }

  pub fn update_digest(&mut self) -> core::result::Result<(), Never> {
    self.digest = {
      let Ok(explicit_value) = hb_set_digest_t::new();
      explicit_value
    };
    let Ok(()) = self.digest.add_array(self.info.iter().map(|i| i.glyph_id));

    Ok(())
  }

  pub fn update_glyph_set(&mut self) -> core::result::Result<(), Never> {
    let ::core::result::Result::Ok(()) = self.glyph_set.clear();
    let ::core::result::Result::Ok(()) = self
      .glyph_set
      .extend_unsorted(self.info.iter().map(|i| i.glyph_id));

    Ok(())
  }

  fn clear(&mut self) -> core::result::Result<(), Never> {
    self.direction = Direction::Invalid;
    self.script = None;
    self.language = None;

    self.state = BufferState::Ready;
    self.storage = BufferStorage::Input;

    self.idx = 0;
    self.info.clear();
    self.pos.clear();
    self.len = 0;
    self.out_len = 0;

    self.context = Default::default();
    self.context_len = [0, 0];

    self.serial = 0;
    self.scratch_flags = HB_BUFFER_SCRATCH_FLAG_DEFAULT;
    self.cluster_level = HB_BUFFER_CLUSTER_LEVEL_DEFAULT;
    self.not_found_variation_selector = None;

    Ok(())
  }

  #[inline]
  #[must_use]
  pub fn backtrack_len(&self) -> core::result::Result<u64, Never> {
    Ok(
      match Flag::from(matches!(
        self.storage,
        BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
      )) {
        Flag::Set => self.out_len,
        Flag::Clear => self.idx,
      },
    )
  }

  #[inline]
  #[must_use]
  pub fn lookahead_len(&self) -> core::result::Result<u64, Never> {
    Ok(self.len.wrapping_sub(self.idx))
  }

  #[inline]
  fn next_serial(&mut self) -> core::result::Result<u8, Never> {
    self.serial = self.serial.wrapping_add(1);

    match self.serial {
      0 => {
        self.serial = u8::wrapping_add(self.serial, 1);
      }
      _ => {}
    }

    Ok(self.serial)
  }

  fn add(
    &mut self,
    crate::arguments::ClusterInput { codepoint, cluster }: crate::arguments::ClusterInput,
  ) -> core::result::Result<(), Never> {
    match self.ensure(self.len.wrapping_add(1)) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    *match self.info.font_record_mut(self.len) {
      Ok(element) => element,
      Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
    } = GlyphInfo {
      glyph_id: codepoint,
      cluster,
      ..GlyphInfo::default()
    };
    self.len = self.len.wrapping_add(1);

    Ok(())
  }

  #[inline]
  pub fn reverse(&mut self) -> core::result::Result<(), Never> {
    let Ok(is_empty) = self.is_empty();

    match is_empty {
      crate::explicit_answers::Emptiness::Empty => return Ok(()),
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    let Ok(()) = self.reverse_range(0..self.len);

    Ok(())
  }

  pub fn reverse_range(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match LowerBound::from(end.wrapping_sub(start) < 2) {
      LowerBound::Below => return Ok(()),
      LowerBound::NotBelow => {}
    }

    let Ok(indices) = console_core_number_conversion::indices(start..end);
    (*match self.info.get_mut(indices) {
      Some(element) => element,
      None => return self.record_limit(crate::BufferLimit::GlyphIndex),
    })
    .reverse();

    match Flag::from(matches!(self.storage, BufferStorage::Positions)) {
      Flag::Set => {
        (*match self.pos.get_mut({
          let Ok(range) = console_core_number_conversion::indices(start..end);
          range
        }) {
          Some(element) => element,
          None => return self.record_limit(crate::BufferLimit::GlyphIndex),
        })
        .reverse();
      }
      Flag::Clear => {}
    }

    Ok(())
  }

  pub fn reverse_groups<F>(
    &mut self,
    group: F,
    cluster_merge: crate::explicit_answers::ClusterMerge,
  ) -> core::result::Result<(), Never>
  where
    F: Fn(&GlyphInfo, &GlyphInfo) -> bool,
  {
    let merge_clusters = matches!(cluster_merge, crate::explicit_answers::ClusterMerge::Merge);

    let Ok(is_empty) = self.is_empty();

    match is_empty {
      crate::explicit_answers::Emptiness::Empty => return Ok(()),
      crate::explicit_answers::Emptiness::NonEmpty => {}
    }

    let mut start = 0;
    let mut i = 1;

    let i_steps = i..self.len;

    for _i_step in i_steps {
      match PatternMatch::from(group(
        match self.info.font_record(u64::wrapping_sub(i, 1)) {
          Ok(element) => element,
          Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
        },
        match self.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
        },
      )) {
        PatternMatch::Mismatched => {
          match Flag::from(merge_clusters) {
            Flag::Set => {
              let Ok(()) = self.merge_clusters(start..i);
            }
            Flag::Clear => {}
          }

          let Ok(()) = self.reverse_range(start..i);
          start = i;
        }
        PatternMatch::Matched => {}
      }

      i = u64::wrapping_add(i, 1);
    }

    match Flag::from(merge_clusters) {
      Flag::Set => {
        let Ok(()) = self.merge_clusters(start..i);
      }
      Flag::Clear => {}
    }

    let Ok(()) = self.reverse_range(start..i);

    let Ok(()) = self.reverse();

    Ok(())
  }

  #[must_use]
  pub fn take_grapheme(&self, cursor: &mut u64) -> Result<Option<core::ops::Range<u64>>, Never> {
    let start = *cursor;
    let Ok(range) = console_core_number_conversion::indices(start..self.len);
    let remaining = match self.info.get(range) {
      Some([_, rest @ ..]) => rest,
      Some([]) | None => return Ok(None),
    };

    let mut end = start.within_limits_add(1);

    for next in remaining {
      match next.is_continuation() {
        Ok(crate::explicit_answers::ContinuationClass::Continuation) => {
          end = end.within_limits_add(1)
        }
        Ok(crate::explicit_answers::ContinuationClass::Other) => break,
      }
    }

    *cursor = end;
    Ok(Some(start..end))
  }

  #[inline]
  fn reset_clusters(&mut self) -> core::result::Result<(), Never> {
    for (i, info) in self.info.iter_mut().enumerate() {
      info.cluster = {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
        migrated_value
      };
    }

    Ok(())
  }

  pub fn guess_segment_properties(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.prepare_script();

    match Equality::from(self.direction == Direction::Invalid) {
      Equality::Equal => {
        match self.script {
          Some(script) => {
            let Ok(()) = self.prepare_direction(script);
          }
          None => {}
        }

        match Equality::from(self.direction == Direction::Invalid) {
          Equality::Equal => {
            self.direction = Direction::LeftToRight;
          }
          Equality::Unequal => {}
        }
      }
      Equality::Unequal => {}
    }

    Ok(())
  }

  fn prepare_script(&mut self) -> Result<(), Never> {
    match crate::explicit_answers::Presence::from(self.script.is_some()) {
      crate::explicit_answers::Presence::Absent => {
        for info in &self.info {
          match ({
            let Ok(explicit_value) = info.as_codepoint();
            explicit_value
          })
          .script()
          {
            script::COMMON | script::INHERITED | script::UNKNOWN => {}
            s => {
              self.script = Some(s);
              break;
            }
          }
        }
      }
      crate::explicit_answers::Presence::Present => {}
    }

    Ok(())
  }

  fn prepare_direction(&mut self, script: Script) -> Result<(), Never> {
    self.direction = match Direction::from_script(script) {
      Ok(Some(found_value)) => found_value,
      Ok(None) => Default::default(),
    };
    Ok(())
  }

  pub fn sync(&mut self) -> core::result::Result<(), Never> {
    match Requirements::from(matches!(
      self.storage,
      BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
    )) {
      Requirements::Met => {}
      Requirements::Unmet => {
        return self.record_limit(BufferLimit::StorageConflict);
      }
    }

    match Requirements::from(self.idx <= self.len) {
      Requirements::Met => {}
      Requirements::Unmet => {
        return self.record_limit(BufferLimit::GlyphIndex);
      }
    }

    self.sync_next_glyphs()
  }

  fn sync_next_glyphs(&mut self) -> core::result::Result<(), Never> {
    match self.state {
      BufferState::Failed(_) => {
        self.storage = BufferStorage::Input;
        self.out_len = 0;
        self.idx = 0;
        return Ok(());
      }
      BufferState::Ready => {}
    }

    let Ok(()) = self.next_glyphs(self.len.wrapping_sub(self.idx));

    match Flag::from(matches!(self.storage, BufferStorage::SeparateOutput)) {
      Flag::Set => {
        let info: Vec<GlyphPosition> = bytemuck::cast_vec(core::mem::take(&mut self.info));
        let pos: Vec<GlyphInfo> = bytemuck::cast_vec(core::mem::take(&mut self.pos));
        self.pos = info;
        self.info = pos;
      }
      Flag::Clear => {}
    }

    self.len = self.out_len;

    self.storage = BufferStorage::Input;
    self.out_len = 0;
    self.idx = 0;

    Ok(())
  }

  pub fn clear_output(&mut self) -> core::result::Result<(), Never> {
    self.storage = BufferStorage::InPlaceOutput;

    self.idx = 0;
    self.out_len = 0;

    Ok(())
  }

  pub fn clear_positions(&mut self) -> core::result::Result<(), Never> {
    self.storage = BufferStorage::Positions;

    self.out_len = 0;

    for pos in &mut self.pos {
      *pos = GlyphPosition::default();
    }

    Ok(())
  }

  pub fn replace_glyphs(
    &mut self,
    crate::arguments::GlyphCounts { num_in, num_out }: crate::arguments::GlyphCounts,
    glyph_data: &[u32],
  ) -> core::result::Result<(), Never> {
    match self.make_room_for(crate::arguments::GlyphCounts { num_in, num_out }) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    match Requirements::from(num_in <= self.len.within_limits_subtract(self.idx)) {
      Requirements::Met => {}
      Requirements::Unmet => {
        return self.record_limit(BufferLimit::GlyphIndex);
      }
    }

    let Ok(()) = self.merge_clusters(self.idx..self.idx.wrapping_add(num_in));

    let orig_info = *match self.info.font_record(self.idx) {
      Ok(element) => element,
      Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
    };

    let Ok(indices_to) = console_core_number_conversion::indices_to(..num_out);
    let replacement = match glyph_data.get(indices_to) {
      Some(glyphs) => glyphs,
      None => return self.record_limit(crate::BufferLimit::GlyphIndex),
    };

    for (offset, &glyph_id) in replacement.iter().enumerate() {
      let Ok(fixed_index) = console_core_number_conversion::fixed_index(offset);
      let Ok(()) = self.set_out_info(
        self.out_len.wrapping_add(fixed_index),
        GlyphInfo {
          glyph_id,
          ..orig_info
        },
      );
    }

    self.idx = self.idx.wrapping_add(num_in);
    self.out_len = self.out_len.wrapping_add(num_out);

    Ok(())
  }

  pub fn replace_glyph(&mut self, glyph_index: u32) -> core::result::Result<(), Never> {
    match (
      Alternatives::from(matches!(self.storage, BufferStorage::SeparateOutput)),
      Alternatives::from(self.out_len != self.idx),
    ) {
      (Alternatives::Any, _) | (_, Alternatives::Any) => {
        match self.make_room_for(crate::arguments::GlyphCounts {
          num_in: 1,
          num_out: 1,
        }) {
          Err(_limit_recorded_in_buffer) => return Ok(()),
          Ok(()) => {}
        }

        let Ok(()) = self.set_out_info(
          self.out_len,
          *match self.info.font_record(self.idx) {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          },
        );
      }
      (Alternatives::None, Alternatives::None) => {}
    }

    self.finish_output_glyph(glyph_index, GlyphInput::Consume)
  }

  fn finish_output_glyph(
    &mut self,
    glyph_index: u32,
    input: GlyphInput,
  ) -> core::result::Result<(), Never> {
    let Ok(position) = console_core_number_conversion::index(self.out_len);
    let Ok(output) = self.out_info_mut();

    match output.get_mut(position) {
      Some(glyph) => glyph.glyph_id = glyph_index,
      None => return self.record_limit(crate::BufferLimit::GlyphIndex),
    }

    match input {
      GlyphInput::Consume => self.idx = self.idx.wrapping_add(1),
      GlyphInput::Retain => {}
    }

    self.out_len = self.out_len.wrapping_add(1);

    Ok(())
  }

  pub fn output_glyph(&mut self, glyph_index: u32) -> core::result::Result<(), Never> {
    match self.make_room_for(crate::arguments::GlyphCounts {
      num_in: 0,
      num_out: 1,
    }) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    match Requirements::from((&self.idx, &self.out_len) == (&self.len, &0)) {
      Requirements::Met => return Ok(()),
      Requirements::Unmet => {}
    }

    let out_len = self.out_len;

    match LowerBound::from(self.idx < self.len) {
      LowerBound::Below => {
        let Ok(()) = self.set_out_info(
          out_len,
          *match self.info.font_record(self.idx) {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          },
        );
      }
      LowerBound::NotBelow => {
        let info = *match ({
          let Ok(explicit_value) = self.out_info();
          explicit_value
        })
        .get({
          let Ok(position) = console_core_number_conversion::index(out_len.wrapping_sub(1));
          position
        }) {
          Some(item) => item,
          None => return self.record_limit(crate::BufferLimit::GlyphIndex),
        };
        let Ok(()) = self.set_out_info(out_len, info);
      }
    }

    self.finish_output_glyph(glyph_index, GlyphInput::Retain)
  }

  pub fn output_info(&mut self, glyph_info: GlyphInfo) -> core::result::Result<(), Never> {
    match self.make_room_for(crate::arguments::GlyphCounts {
      num_in: 0,
      num_out: 1,
    }) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    let Ok(()) = self.set_out_info(self.out_len, glyph_info);
    self.out_len = self.out_len.wrapping_add(1);

    Ok(())
  }

  #[doc = " Copies glyph at idx to output but doesn't advance idx."]
  pub fn copy_glyph(&mut self) -> core::result::Result<(), Never> {
    match self.make_room_for(crate::arguments::GlyphCounts {
      num_in: 0,
      num_out: 1,
    }) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    let Ok(()) = self.set_out_info(
      self.out_len,
      *match self.info.font_record(self.idx) {
        Ok(element) => element,
        Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
      },
    );
    self.out_len = self.out_len.wrapping_add(1);

    Ok(())
  }

  #[doc = " Copies glyph at idx to output and advance idx."]
  #[doc = ""]
  #[doc = " If there's no output, just advance idx."]
  #[inline(always)]
  pub fn next_glyph(&mut self) -> core::result::Result<(), Never> {
    self.next_glyphs(1)
  }

  #[inline]
  pub fn next_glyphs(&mut self, n: u64) -> core::result::Result<(), Never> {
    match self.storage {
      BufferStorage::Input | BufferStorage::Positions => {}
      BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput => {
        match (self.storage, self.out_len == self.idx) {
          (BufferStorage::InPlaceOutput, true) => {}
          _ => match self.copy_next_glyphs(n) {
            Ok(()) => {}
            Err(limit) => return self.record_limit(limit),
          },
        }

        self.out_len = self.out_len.wrapping_add(n);
      }
    }

    self.idx = self.idx.wrapping_add(n);

    Ok(())
  }

  fn copy_next_glyphs(&mut self, n: u64) -> Result<(), BufferLimit> {
    self.ensure(self.out_len.wrapping_add(n))?;

    for i in 0..n {
      let glyph = self.cur(i)?;
      let Ok(()) = self.set_out_info(self.out_len.wrapping_add(i), *glyph);
    }

    Ok(())
  }

  #[doc = " Advance idx without copying to output."]
  pub fn skip_glyph(&mut self) -> core::result::Result<(), Never> {
    self.idx = self.idx.wrapping_add(1);

    Ok(())
  }

  pub fn reset_masks(&mut self, mask: hb_mask_t) -> core::result::Result<(), Never> {
    for info in match self.info.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..self.len);
      range
    }) {
      Some(element) => element,
      None => return self.record_limit(crate::BufferLimit::GlyphIndex),
    } {
      info.mask = mask;
    }

    Ok(())
  }

  pub fn set_masks(
    &mut self,
    crate::arguments::MaskUpdate { mut value, mask }: crate::arguments::MaskUpdate,
    core::ops::Range {
      start: cluster_start,
      end: cluster_end,
    }: core::ops::Range<u32>,
  ) -> core::result::Result<(), Never> {
    match Equality::from(mask == 0) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let not_mask = !mask;
    value &= mask;

    {
      let Ok(amount) = console_core_number_conversion::wrapped::<_, i32>(self.len);
      self.max_ops = i32::wrapping_sub(self.max_ops, amount);
    };

    let Ok(()) = self.set_max_ops();

    match Requirements::from(matches!(
      (cluster_start, cluster_end),
      (0, crate::hb::common::HB_FEATURE_GLOBAL_END)
    )) {
      Requirements::Met => {
        for info in match self.info.get_mut({
          let Ok(range) = console_core_number_conversion::indices_to(..self.len);
          range
        }) {
          Some(element) => element,
          None => return self.record_limit(crate::BufferLimit::GlyphIndex),
        } {
          info.mask = (info.mask & not_mask) | value;
        }

        return Ok(());
      }
      Requirements::Unmet => {}
    }

    for info in match self.info.get_mut({
      let Ok(range) = console_core_number_conversion::indices_to(..self.len);
      range
    }) {
      Some(element) => element,
      None => return self.record_limit(crate::BufferLimit::GlyphIndex),
    } {
      match Requirements::from((cluster_start..cluster_end).contains(&info.cluster)) {
        Requirements::Met => {
          info.mask = (info.mask & not_mask) | value;
        }
        Requirements::Unmet => {}
      }
    }

    Ok(())
  }

  fn set_max_ops(&mut self) -> Result<(), Never> {
    match LowerBound::from(self.max_ops < 0) {
      LowerBound::Below => {
        let Ok(()) = self.record_limit(BufferLimit::Operations);
      }
      LowerBound::NotBelow => {}
    }

    Ok(())
  }

  #[inline(always)]
  pub fn merge_clusters(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match LowerBound::from(end.wrapping_sub(start) < 2) {
      LowerBound::Below => return Ok(()),
      LowerBound::NotBelow => {}
    }

    let Ok(is_monotone) = ({
      let Ok(explicit_value) = BufferClusterLevel::new(self.cluster_level);
      explicit_value
    })
    .is_monotone();

    match is_monotone {
      MonotoneClass::Other => {
        let Ok(()) = self.unsafe_to_break(Some(start), Some(end));
        return Ok(());
      }
      MonotoneClass::Monotone => {}
    }

    let Ok(()) = self.merge_clusters_impl(start..end);

    Ok(())
  }

  fn merge_clusters_impl(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match self.merge_clusters_impl_checked(core::ops::Range { start, end }) {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn merge_clusters_impl_checked(
    &mut self,
    core::ops::Range { mut start, mut end }: core::ops::Range<u64>,
  ) -> Result<(), crate::BufferLimit> {
    let Ok(amount) = console_core_number_conversion::wrapped::<_, i32>(end.wrapping_sub(start));
    self.max_ops = i32::wrapping_sub(self.max_ops, amount);

    match LowerBound::from(self.max_ops < 0) {
      LowerBound::Below => {
        let Ok(()) = self.record_limit(BufferLimit::Operations);
      }
      LowerBound::NotBelow => {}
    }

    let Ok(indices) = console_core_number_conversion::indices(start..end);
    let glyphs = self
      .info
      .get(indices)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let cluster = glyphs
      .iter()
      .map(|info| info.cluster)
      .min()
      .ok_or(BufferLimit::GlyphIndex)?;

    let glyph = self.info.glyph_record(end.wrapping_sub(1))?;

    match Equality::from(cluster == glyph.cluster) {
      Equality::Unequal => {
        let end_steps = end..self.len;

        for _end_step in end_steps {
          let glyph_2 = self.info.glyph_record(end.wrapping_sub(1))?;
          let adjacent = self.info.glyph_record(end)?;

          match Requirements::from(glyph_2.cluster == adjacent.cluster) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          end = end.wrapping_add(1);
        }
      }
      Equality::Equal => {}
    }

    let glyph_start = self.info.glyph_record(start)?;

    match Equality::from(cluster == glyph_start.cluster) {
      Equality::Unequal => {
        let idx_steps = self.idx..start;

        for _idx_step in idx_steps {
          let glyph_3 = self.info.glyph_record(start.wrapping_sub(1))?;
          let adjacent_2 = self.info.glyph_record(start)?;

          match Requirements::from(glyph_3.cluster == adjacent_2.cluster) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          start = start.wrapping_sub(1);
        }
      }
      Equality::Equal => {}
    }

    let idx_requirements = self.prepare_idx_requirements(start, cluster)?;

    match idx_requirements {
      Requirements::Met => {
        let mut i = self.out_len;

        let i_steps = 0..i;

        for _i_step in i_steps {
          let Ok(out_info_2) = self.out_info();

          let glyph_4 = out_info_2
            .get({
              let Ok(position) = console_core_number_conversion::index(i.wrapping_sub(1));
              position
            })
            .ok_or(crate::BufferLimit::GlyphIndex)?;
          let adjacent_4 = self.info.glyph_record(start)?;

          match Requirements::from(glyph_4.cluster == adjacent_4.cluster) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          let target = ({
            let Ok(explicit_value) = self.out_info_mut();
            explicit_value
          })
          .get_mut({
            let Ok(position) = console_core_number_conversion::index(i.wrapping_sub(1));
            position
          })
          .ok_or(crate::BufferLimit::GlyphIndex)?;
          let Ok(()) =
            Self::set_cluster(target, crate::arguments::ClusterFlags { cluster, mask: 0 });
          i = i.wrapping_sub(1);
        }
      }
      Requirements::Unmet => {}
    }

    let glyphs_2 = self
      .info
      .get_mut({
        let Ok(range) = console_core_number_conversion::indices(start..end);
        range
      })
      .ok_or(crate::BufferLimit::GlyphIndex)?;

    for info in glyphs_2 {
      let Ok(()) = Self::set_cluster(info, crate::arguments::ClusterFlags { cluster, mask: 0 });
    }

    Ok(())
  }

  fn prepare_idx_requirements(
    &mut self,
    start: u64,
    cluster: u32,
  ) -> Result<Requirements, crate::BufferLimit> {
    Ok(match Requirements::from(self.idx == start) {
      Requirements::Met => Requirements::from(
        ({
          let adjacent_3 = self.info.glyph_record(start)?;
          adjacent_3
        })
        .cluster
          != cluster,
      ),
      Requirements::Unmet => Requirements::Unmet,
    })
  }

  pub fn merge_grapheme_clusters(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match LowerBound::from(end.wrapping_sub(start) < 2) {
      LowerBound::Below => return Ok(()),
      LowerBound::NotBelow => {}
    }

    let Ok(is_graphemes) = ({
      let Ok(explicit_value) = BufferClusterLevel::new(self.cluster_level);
      explicit_value
    })
    .is_graphemes();

    match is_graphemes {
      GraphemesClass::Other => {
        let Ok(()) = self.unsafe_to_break(Some(start), Some(end));
        return Ok(());
      }
      GraphemesClass::Graphemes => {}
    }

    let Ok(()) = self.merge_clusters_impl(start..end);

    Ok(())
  }

  pub fn merge_out_clusters(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match LowerBound::from(end.wrapping_sub(start) < 2) {
      LowerBound::Below => return Ok(()),
      LowerBound::NotBelow => {}
    }

    let Ok(is_monotone) = ({
      let Ok(explicit_value) = BufferClusterLevel::new(self.cluster_level);
      explicit_value
    })
    .is_monotone();

    match is_monotone {
      MonotoneClass::Other => return Ok(()),
      MonotoneClass::Monotone => {}
    }

    let Ok(()) = self.merge_out_clusters_impl(start..end);

    Ok(())
  }

  pub fn merge_out_grapheme_clusters(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match LowerBound::from(end.wrapping_sub(start) < 2) {
      LowerBound::Below => return Ok(()),
      LowerBound::NotBelow => {}
    }

    let Ok(is_graphemes) = ({
      let Ok(explicit_value) = BufferClusterLevel::new(self.cluster_level);
      explicit_value
    })
    .is_graphemes();

    match is_graphemes {
      GraphemesClass::Other => return Ok(()),
      GraphemesClass::Graphemes => {}
    }

    let Ok(()) = self.merge_out_clusters_impl(start..end);

    Ok(())
  }

  fn merge_out_clusters_impl(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
  ) -> core::result::Result<(), Never> {
    match self.merge_out_clusters_impl_checked(core::ops::Range { start, end }) {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn merge_out_clusters_impl_checked(
    &mut self,
    core::ops::Range { mut start, mut end }: core::ops::Range<u64>,
  ) -> Result<(), crate::BufferLimit> {
    let Ok(amount) = console_core_number_conversion::wrapped::<_, i32>(end.wrapping_sub(start));
    self.max_ops = i32::wrapping_sub(self.max_ops, amount);

    match LowerBound::from(self.max_ops < 0) {
      LowerBound::Below => {
        let Ok(()) = self.record_limit(BufferLimit::Operations);
      }
      LowerBound::NotBelow => {}
    }

    let Ok(out_info_2) = self.out_info();
    let Ok(end_range) = console_core_number_conversion::indices(start..end);
    let glyphs = out_info_2
      .get(end_range)
      .ok_or(crate::BufferLimit::GlyphIndex)?;
    let cluster = glyphs
      .iter()
      .map(|info| info.cluster)
      .min()
      .ok_or(BufferLimit::GlyphIndex)?;

    let start_steps = 0..start;

    for _start_step in start_steps {
      let Ok(output) = self.out_info();
      let left = output.glyph_record(start.wrapping_sub(1))?;
      let right = output.glyph_record(start)?;

      match Requirements::from(left.cluster == right.cluster) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      start = start.wrapping_sub(1);
    }

    let end_steps = end..self.out_len;

    for _end_step in end_steps {
      let Ok(output) = self.out_info();
      let left = output.glyph_record(end.wrapping_sub(1))?;
      let right = output.glyph_record(end)?;

      match Requirements::from(left.cluster == right.cluster) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      end = end.wrapping_add(1);
    }

    match Equality::from(end == self.out_len) {
      Equality::Equal => {
        let mut i = self.idx;

        let i_steps = i..self.len;

        for _i_step in i_steps {
          let glyph_i = self.info.glyph_record(i)?;
          let adjacent_7 = ({
            let Ok(explicit_value) = self.out_info();
            explicit_value
          })
          .get({
            let Ok(position) = console_core_number_conversion::index(end.wrapping_sub(1));
            position
          })
          .ok_or(crate::BufferLimit::GlyphIndex)?;

          match Requirements::from(glyph_i.cluster == adjacent_7.cluster) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          let target_2 = self.info.glyph_record_mut(i)?;
          let Ok(()) = Self::set_cluster(
            target_2,
            crate::arguments::ClusterFlags { cluster, mask: 0 },
          );
          i = i.wrapping_add(1);
        }
      }
      Equality::Unequal => {}
    }

    let Ok(out_info_mut_2) = self.out_info_mut();
    let Ok(end_range_2) = console_core_number_conversion::indices(start..end);

    let glyphs_2 = out_info_mut_2
      .get_mut(end_range_2)
      .ok_or(crate::BufferLimit::GlyphIndex)?;

    for info in glyphs_2 {
      let Ok(()) = Self::set_cluster(info, crate::arguments::ClusterFlags { cluster, mask: 0 });
    }

    Ok(())
  }

  #[doc = " Merge clusters for deleting current glyph, and skip it."]
  pub fn delete_glyph(&mut self) -> core::result::Result<(), Never> {
    match self.delete_glyph_checked() {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn shares_cluster(&self, cluster: u32) -> Result<Equality, crate::BufferLimit> {
    let next_index = self.idx.wrapping_add(1);

    match LowerBound::from(next_index < self.len) {
      LowerBound::Below => {
        let next = self.info.glyph_record(next_index)?;

        match Equality::from(cluster == next.cluster) {
          Equality::Equal => return Ok(Equality::Equal),
          Equality::Unequal => {}
        }
      }
      LowerBound::NotBelow => {}
    }

    self.shares_output_cluster(cluster)
  }

  fn shares_output_cluster(&self, cluster: u32) -> Result<Equality, crate::BufferLimit> {
    match self.out_len.checked_sub(1) {
      None => Ok(Equality::Unequal),
      Some(last) => {
        let Ok(output) = self.out_info();
        let Ok(position) = console_core_number_conversion::index(last);
        let previous = output.get(position).ok_or(crate::BufferLimit::GlyphIndex)?;
        Ok(Equality::from(cluster == previous.cluster))
      }
    }
  }

  fn delete_glyph_checked(&mut self) -> Result<(), crate::BufferLimit> {
    let glyph = self.info.glyph_record(self.idx)?;
    let cluster = glyph.cluster;
    let shared = self.shares_cluster(cluster)?;

    match shared {
      Equality::Equal => {
        let Ok(()) = self.skip_glyph();
        return Ok(());
      }
      Equality::Unequal => {}
    }

    self.delete_glyph_checked_with_cluster(cluster)
  }

  fn delete_glyph_checked_with_cluster(
    &mut self,
    cluster: u32,
  ) -> Result<(), crate::BufferLimit> {
    match self.out_len {
      0 => {}
      _ => {
        let current = self.info.glyph_record(self.idx)?;
        let mask = current.mask;
        let end = self.out_len;
        let Ok(out) = self.out_info_mut();
        Self::merge_preceding(out, end, crate::arguments::ClusterFlags { cluster, mask })?;
        let Ok(()) = self.skip_glyph();
        return Ok(());
      }
    }

    self.delete_first_glyph()
  }

  fn delete_first_glyph(&mut self) -> Result<(), crate::BufferLimit> {
    match LowerBound::from(self.idx.wrapping_add(1) < self.len) {
      LowerBound::Below => {
        let Ok(()) = self.merge_clusters(self.idx..self.idx.wrapping_add(2));
      }
      LowerBound::NotBelow => {}
    }

    let Ok(()) = self.skip_glyph();

    Ok(())
  }

  pub fn delete_glyphs_inplace(
    &mut self,
    reject: impl Fn(&GlyphInfo) -> bool,
  ) -> core::result::Result<(), Never> {
    match self.delete_glyphs_inplace_checked(reject) {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn delete_glyphs_inplace_checked(
    &mut self,
    reject: impl Fn(&GlyphInfo) -> bool,
  ) -> Result<(), crate::BufferLimit> {
    let mut j = 0;

    for i in 0..self.len {
      let glyph_i = self.info.glyph_record(i)?;

      match PatternMatch::from(reject(glyph_i)) {
        PatternMatch::Matched => {
          let (cluster, wrapping_add_requirements) = self.prepare_cluster(i)?;

          match wrapping_add_requirements {
            Requirements::Met => continue,
            Requirements::Unmet => {}
          }

          match j {
            0 => {}
            _ => {
              let current = self.info.glyph_record(i)?;
              let mask = current.mask;
              Self::merge_preceding(
                &mut self.info,
                j,
                crate::arguments::ClusterFlags { cluster, mask },
              )?;
              continue;
            }
          }

          let Ok(()) = self.prepare_matched(i);

          continue;
        }
        PatternMatch::Mismatched => {}
      }

      match Equality::from(j == i) {
        Equality::Unequal => {
          let glyph_j_source = self.info.glyph_record(i)?;
          let copied_glyph_j_source = *glyph_j_source;
          let glyph_j = self.info.glyph_record_mut(j)?;
          *glyph_j = copied_glyph_j_source;
          let glyph_j_2_source = self.pos.glyph_record(i)?;
          let copied_glyph_j_2_source = *glyph_j_2_source;
          let glyph_j_2 = self.pos.glyph_record_mut(j)?;
          *glyph_j_2 = copied_glyph_j_2_source;
        }
        Equality::Equal => {}
      }

      j = u64::wrapping_add(j, 1);
    }

    self.len = j;

    Ok(())
  }

  fn prepare_cluster(&mut self, i: u64) -> Result<(u32, Requirements), crate::BufferLimit> {
    let glyph_i_2 = self.info.glyph_record(i)?;
    let cluster = glyph_i_2.cluster;

    let wrapping_add_requirements = match Requirements::from(i.wrapping_add(1) < self.len) {
      Requirements::Met => Requirements::from(
        cluster
          == ({
            let adjacent_10 = self.info.glyph_record(i.wrapping_add(1))?;
            adjacent_10
          })
          .cluster,
      ),
      Requirements::Unmet => Requirements::Unmet,
    };
    Ok((cluster, wrapping_add_requirements))
  }

  fn prepare_matched(&mut self, i: u64) -> core::result::Result<(), Never> {
    match LowerBound::from(i.wrapping_add(1) < self.len) {
      LowerBound::Below => {
        let Ok(()) = self.merge_clusters(i..i.wrapping_add(2));
      }
      LowerBound::NotBelow => {}
    }

    Ok(())
  }

  pub fn unsafe_to_break(
    &mut self,
    start: Option<u64>,
    end: Option<u64>,
  ) -> core::result::Result<(), Never> {
    let Ok(()) = self.set_glyph_flags(
      GlyphFlags::UNSAFE_TO_BREAK | GlyphFlags::UNSAFE_TO_CONCAT,
      start,
      end,
      Some(true),
      None,
    );

    Ok(())
  }

  pub fn safe_to_insert_tatweel(
    &mut self,
    start: Option<u64>,
    end: Option<u64>,
  ) -> core::result::Result<(), Never> {
    match self
      .flags
      .includes(BufferFlags::PRODUCE_SAFE_TO_INSERT_TATWEEL)
    {
      Ok(Membership::Excluded) => {
        let Ok(()) = self.unsafe_to_break(start, end);
        return Ok(());
      }
      Ok(Membership::Included) => {}
    }

    let Ok(()) = self.set_glyph_flags(
      GlyphFlags::SAFE_TO_INSERT_TATWEEL,
      start,
      end,
      Some(true),
      None,
    );

    Ok(())
  }

  fn _set_glyph_flags_impl(
    &mut self,
    mask: hb_mask_t,
    core::ops::Range { start, end }: core::ops::Range<u64>,
    glyph_interval: GlyphInterval,
    glyph_source: GlyphSource,
  ) -> core::result::Result<(), Never> {
    match self.set_glyph_flags_impl_checked(
      mask,
      core::ops::Range { start, end },
      glyph_interval,
      glyph_source,
    ) {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn set_glyph_flags_impl_checked(
    &mut self,
    mask: hb_mask_t,
    core::ops::Range { start, end }: core::ops::Range<u64>,
    glyph_interval: GlyphInterval,
    glyph_source: GlyphSource,
  ) -> Result<(), crate::BufferLimit> {
    let from_out_buffer = matches!(glyph_source, GlyphSource::Output);

    let interior = matches!(glyph_interval, GlyphInterval::Interior);

    match (
      Alternatives::from(!from_out_buffer),
      Alternatives::from(!matches!(
        self.storage,
        BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
      )),
    ) {
      (Alternatives::Any, _) | (_, Alternatives::Any) => match Flag::from(interior) {
        Flag::Clear => {
          let Ok(indices) = console_core_number_conversion::indices(start..end);

          let glyphs = self
            .info
            .get_mut(indices)
            .ok_or(crate::BufferLimit::GlyphIndex)?;

          for info in glyphs {
            info.mask |= mask;
          }
        }
        Flag::Set => {
          let Ok(cluster) = self._infos_find_min_cluster(&self.info, start..end, None);
          let Ok(()) = self._infos_set_glyph_flags(
            GlyphSource::Input,
            start..end,
            crate::arguments::ClusterFlags { cluster, mask },
          );
        }
      },
      (Alternatives::None, Alternatives::None) => {
        match Requirements::from(start <= self.out_len) {
          Requirements::Met => {}
          Requirements::Unmet => {
            return Err(BufferLimit::GlyphIndex);
          }
        }

        match Requirements::from(self.idx <= end) {
          Requirements::Met => {}
          Requirements::Unmet => {
            return Err(BufferLimit::GlyphIndex);
          }
        }

        match Flag::from(interior) {
          Flag::Clear => {
            let range_end = self.out_len;

            let Ok(out_info_mut_2) = self.out_info_mut();
            let Ok(range_end_range) = console_core_number_conversion::indices(start..range_end);

            let glyphs_2 = out_info_mut_2
              .get_mut(range_end_range)
              .ok_or(crate::BufferLimit::GlyphIndex)?;

            for info in glyphs_2 {
              info.mask |= mask;
            }

            let Ok(end_range) = console_core_number_conversion::indices(self.idx..end);

            let glyphs_3 = self
              .info
              .get_mut(end_range)
              .ok_or(crate::BufferLimit::GlyphIndex)?;

            for info in glyphs_3 {
              info.mask |= mask;
            }
          }
          Flag::Set => {
            let Ok(mut cluster) = self._infos_find_min_cluster(&self.info, self.idx..end, None);
            cluster = {
              let Ok(out_info_2) = self.out_info();
              let Ok(explicit_value) =
                self._infos_find_min_cluster(out_info_2, start..self.out_len, Some(cluster));
              explicit_value
            };

            let out_len = self.out_len;
            let Ok(()) = self._infos_set_glyph_flags(
              GlyphSource::Output,
              start..out_len,
              crate::arguments::ClusterFlags { cluster, mask },
            );
            let Ok(()) = self._infos_set_glyph_flags(
              GlyphSource::Input,
              self.idx..end,
              crate::arguments::ClusterFlags { cluster, mask },
            );
          }
        }
      }
    };

    Ok(())
  }

  #[doc = " Adds glyph flags in mask to infos with clusters between start and end."]
  #[doc = " The start index will be from out-buffer if from_out_buffer is true."]
  #[doc = " If interior is true, then the cluster having the minimum value is skipped. */"]
  fn set_glyph_flags(
    &mut self,
    flags: GlyphFlags,
    start: Option<u64>,
    end: Option<u64>,
    interior: Option<bool>,
    from_out_buffer: Option<bool>,
  ) -> core::result::Result<(), Never> {
    match (start, end) {
      (Some(start_2), Some(end_2)) => match UpperBound::from(end_2.wrapping_sub(start_2) > 255) {
        UpperBound::Above => return Ok(()),
        UpperBound::NotAbove => {}
      },
      (None, _) | (_, None) => {}
    }

    let Ok((start_3, end_3)) = self.set_min(start, end);
    let interior_2 = match interior {
      Some(option_value) => option_value,
      None => false,
    };
    let from_out_buffer_2 = match from_out_buffer {
      Some(option_value) => option_value,
      None => false,
    };

    let interior_2_requirements = match Requirements::from(interior_2) {
      Requirements::Met => match Requirements::from(!from_out_buffer_2) {
        Requirements::Met => Requirements::from(u64::wrapping_sub(end_3, start_3) < 2),
        Requirements::Unmet => Requirements::Unmet,
      },
      Requirements::Unmet => Requirements::Unmet,
    };

    match interior_2_requirements {
      Requirements::Met => return Ok(()),
      Requirements::Unmet => {}
    }

    let Ok(()) = self._set_glyph_flags_impl(
      flags.0,
      start_3..end_3,
      GlyphInterval::from(interior_2),
      GlyphSource::from(from_out_buffer_2),
    );

    Ok(())
  }

  fn set_min(&mut self, start: Option<u64>, end: Option<u64>) -> Result<(u64, u64), Never> {
    let start_3 = match start {
      Some(option_value) => option_value,
      None => 0,
    };
    let end_3 = min(
      match end {
        Some(found_value) => found_value,
        None => self.len,
      },
      self.len,
    );
    Ok((start_3, end_3))
  }

  pub fn unsafe_to_concat(
    &mut self,
    start: Option<u64>,
    end: Option<u64>,
  ) -> core::result::Result<(), Never> {
    match self.flags.includes(BufferFlags::PRODUCE_UNSAFE_TO_CONCAT) {
      Ok(Membership::Excluded) => return Ok(()),
      Ok(Membership::Included) => {}
    }

    let Ok(()) =
      self.set_glyph_flags(GlyphFlags::UNSAFE_TO_CONCAT, start, end, Some(false), None);

    Ok(())
  }

  pub fn unsafe_to_break_from_outbuffer(
    &mut self,
    start: Option<u64>,
    end: Option<u64>,
  ) -> core::result::Result<(), Never> {
    let Ok(()) = self.set_glyph_flags(
      GlyphFlags::UNSAFE_TO_BREAK | GlyphFlags::UNSAFE_TO_CONCAT,
      start,
      end,
      Some(true),
      Some(true),
    );

    Ok(())
  }

  pub fn unsafe_to_concat_from_outbuffer(
    &mut self,
    start: Option<u64>,
    end: Option<u64>,
  ) -> core::result::Result<(), Never> {
    match self.flags.includes(BufferFlags::PRODUCE_UNSAFE_TO_CONCAT) {
      Ok(Membership::Excluded) => return Ok(()),
      Ok(Membership::Included) => {}
    }

    let Ok(()) = self.set_glyph_flags(
      GlyphFlags::UNSAFE_TO_CONCAT,
      start,
      end,
      Some(false),
      Some(true),
    );

    Ok(())
  }

  pub fn move_to(&mut self, i: u64) -> Result<(), BufferLimit> {
    match Flag::from(matches!(
      self.storage,
      BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
    )) {
      Flag::Clear => {
        match Requirements::from(i <= self.len) {
          Requirements::Met => {}
          Requirements::Unmet => {
            let Ok(()) = self.record_limit(BufferLimit::GlyphIndex);
            return Err(BufferLimit::GlyphIndex);
          }
        }

        self.idx = i;
        return Ok(());
      }
      Flag::Set => {}
    }

    self.move_to_out_len(i)?;

    match LowerBound::from(self.out_len < i) {
      LowerBound::Below => {
        let count = self.move_to_for_wrapping_sub(i)?;

        self.idx = self.idx.wrapping_add(count);
        self.out_len = self.out_len.wrapping_add(count);
      }
      LowerBound::NotBelow => {
        match UpperBound::from(self.out_len > i) {
          UpperBound::NotAbove => return Ok(()),
          UpperBound::Above => {}
        }

        let count = self.move_to_wrapping_sub(i)?;

        self.idx = self.idx.wrapping_sub(count);
        self.out_len = self.out_len.wrapping_sub(count);

        for j in 0..count {
          *match self.info.font_record_mut(self.idx.wrapping_add(j)) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Err(BufferLimit::GlyphIndex),
          } = *match ({
            let Ok(explicit_value) = self.out_info();
            explicit_value
          })
          .get({
            let Ok(position) =
              console_core_number_conversion::index(self.out_len.wrapping_add(j));
            position
          }) {
            Some(element) => element,
            None => return Err(BufferLimit::GlyphIndex),
          };
        }
      }
    }

    Ok(())
  }

  fn move_to_out_len(&mut self, i: u64) -> Result<(), BufferLimit> {
    match self.state {
      BufferState::Failed(limit) => return Err(limit),
      BufferState::Ready => {}
    }

    match Requirements::from(
      i <= self
        .out_len
        .within_limits_add(self.len.within_limits_subtract(self.idx)),
    ) {
      Requirements::Met => {}
      Requirements::Unmet => {
        let Ok(()) = self.record_limit(BufferLimit::GlyphIndex);
        return Err(BufferLimit::GlyphIndex);
      }
    }

    Ok(())
  }

  fn move_to_for_wrapping_sub(&mut self, i: u64) -> Result<u64, BufferLimit> {
    let count = i.wrapping_sub(self.out_len);
    self.make_room_for(crate::arguments::GlyphCounts {
      num_in: count,
      num_out: count,
    })?;

    for j in 0..count {
      let Ok(()) = self.set_out_info(
        self.out_len.wrapping_add(j),
        *match self.info.font_record(self.idx.wrapping_add(j)) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Err(BufferLimit::GlyphIndex),
        },
      );
    }

    Ok(count)
  }

  fn move_to_wrapping_sub(&mut self, i: u64) -> Result<u64, BufferLimit> {
    let count = self.out_len.wrapping_sub(i);

    match LowerBound::from(self.idx < count) {
      LowerBound::Below => self.shift_forward(count.wrapping_sub(self.idx))?,
      LowerBound::NotBelow => {}
    }

    match Requirements::from(self.idx >= count) {
      Requirements::Met => {}
      Requirements::Unmet => {
        let Ok(()) = self.record_limit(BufferLimit::GlyphIndex);
        return Err(BufferLimit::GlyphIndex);
      }
    }

    Ok(count)
  }

  #[inline(always)]
  pub fn ensure(&mut self, size: u64) -> Result<(), BufferLimit> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(self.info.len());

    match crate::explicit_answers::Maximum::from(size <= fixed_index) {
      crate::explicit_answers::Maximum::Within => Ok(()),
      crate::explicit_answers::Maximum::Outside => self.enlarge(size),
    }
  }

  fn enlarge(&mut self, size: u64) -> Result<(), BufferLimit> {
    match UpperBound::from(size > self.max_len.min(Self::MAX_LEN_DEFAULT)) {
      UpperBound::Above => {
        let Ok(()) = self.record_limit(BufferLimit::Length);
        return Err(BufferLimit::Length);
      }
      UpperBound::NotAbove => {}
    }

    self.enlarge_size(size)
  }

  fn enlarge_size(&mut self, size: u64) -> Result<(), BufferLimit> {
    let Ok(length) = console_core_number_conversion::index(size);
    let Ok(in_use) = console_core_number_conversion::fixed_index(self.info.len());
    let Ok(additional) =
      console_core_number_conversion::index(size.within_limits_subtract(in_use));

    match self.info.try_reserve(additional.min(0x3FFF_FFFF)) {
      Ok(()) => {}
      Err(_insufficient_memory) => {
        let Ok(()) = self.record_limit(BufferLimit::Length);
        return Err(BufferLimit::Length);
      }
    }

    let Ok(positions) = console_core_number_conversion::fixed_index(self.pos.len());
    let Ok(extra) = console_core_number_conversion::index(size.within_limits_subtract(positions));

    match self.pos.try_reserve(extra.min(0x3FFF_FFFF)) {
      Ok(()) => {}
      Err(_insufficient_memory) => {
        let Ok(()) = self.record_limit(BufferLimit::Length);
        return Err(BufferLimit::Length);
      }
    }

    self
      .info
      .resize(length.min(0x3FFF_FFFF), GlyphInfo::default());
    self
      .pos
      .resize(length.min(0x3FFF_FFFF), GlyphPosition::default());
    Ok(())
  }

  fn make_room_for(
    &mut self,
    crate::arguments::GlyphCounts { num_in, num_out }: crate::arguments::GlyphCounts,
  ) -> Result<(), BufferLimit> {
    self.ensure(self.out_len.wrapping_add(num_out))?;

    let requirements =
      match Requirements::from(!matches!(self.storage, BufferStorage::SeparateOutput)) {
        Requirements::Met => {
          Requirements::from(self.out_len.wrapping_add(num_out) > self.idx.wrapping_add(num_in))
        }
        Requirements::Unmet => Requirements::Unmet,
      };

    self.make_requirements(requirements)
  }

  fn make_requirements(&mut self, requirements: Requirements) -> Result<(), BufferLimit> {
    match requirements {
      Requirements::Met => {
        self.make_met()?;
      }
      Requirements::Unmet => {}
    }

    Ok(())
  }

  fn make_met(&mut self) -> Result<(), BufferLimit> {
    match Requirements::from(matches!(
      self.storage,
      BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
    )) {
      Requirements::Met => {}
      Requirements::Unmet => {
        let Ok(()) = self.record_limit(BufferLimit::StorageConflict);
        return Err(BufferLimit::StorageConflict);
      }
    }

    self.storage = BufferStorage::SeparateOutput;

    for i in 0..self.out_len {
      let Ok(()) = self.set_out_info(
        i,
        *match self.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Err(BufferLimit::GlyphIndex),
        },
      );
    }

    Ok(())
  }

  fn shift_forward(&mut self, count: u64) -> Result<(), BufferLimit> {
    self.shift_forward_ensure(count)?;

    for i in (0..self.len.wrapping_sub(self.idx)).rev() {
      *match self
        .info
        .font_record_mut(self.idx.wrapping_add(count).wrapping_add(i))
      {
        Ok(element) => element,
        Err(_out_of_bounds) => return Err(BufferLimit::GlyphIndex),
      } = *match self.info.font_record(self.idx.wrapping_add(i)) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Err(BufferLimit::GlyphIndex),
      };
    }

    self.shift_forward_wrapping_add(count)
  }

  fn shift_forward_ensure(&mut self, count: u64) -> Result<(), BufferLimit> {
    match Requirements::from(matches!(
      self.storage,
      BufferStorage::InPlaceOutput | BufferStorage::SeparateOutput
    )) {
      Requirements::Met => {}
      Requirements::Unmet => {
        let Ok(()) = self.record_limit(BufferLimit::StorageConflict);
        return Err(BufferLimit::StorageConflict);
      }
    }

    self.ensure(self.len.wrapping_add(count))?;

    {
      let Ok(amount) =
        console_core_number_conversion::wrapped::<_, i32>(self.len.wrapping_sub(self.idx));
      self.max_ops = i32::wrapping_sub(self.max_ops, amount);
    };

    match LowerBound::from(self.max_ops < 0) {
      LowerBound::Below => {
        let Ok(()) = self.record_limit(BufferLimit::Operations);
        return Err(BufferLimit::Operations);
      }
      LowerBound::NotBelow => {}
    }

    Ok(())
  }

  fn shift_forward_wrapping_add(&mut self, count: u64) -> Result<(), BufferLimit> {
    match UpperBound::from(self.idx.wrapping_add(count) > self.len) {
      UpperBound::Above => {
        for info in match self.info.get_mut({
          let Ok(range) =
            console_core_number_conversion::indices(self.len..self.idx.wrapping_add(count));
          range
        }) {
          Some(element) => element,
          None => return Err(BufferLimit::GlyphIndex),
        } {
          *info = GlyphInfo::default();
        }
      }
      UpperBound::NotAbove => {}
    }

    self.len = self.len.wrapping_add(count);
    self.idx = self.idx.wrapping_add(count);

    Ok(())
  }

  pub fn sort(
    &mut self,
    core::ops::Range { start, end }: core::ops::Range<u64>,
    cmp: impl Fn(&GlyphInfo, &GlyphInfo) -> bool,
  ) -> core::result::Result<(), Never> {
    match Requirements::from(!matches!(self.storage, BufferStorage::Positions)) {
      Requirements::Met => {}
      Requirements::Unmet => {
        return self.record_limit(BufferLimit::StorageConflict);
      }
    }

    for i in start.wrapping_add(1)..end {
      let mut j = i;

      let j_steps = start..j;

      'over__j_step_2: for _j_step in j_steps {
        match Requirements::from(cmp(
          match self.info.font_record(j.wrapping_sub(1)) {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          },
          match self.info.font_record(i) {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          },
        )) {
          Requirements::Met => {}
          Requirements::Unmet => break 'over__j_step_2,
        }

        j = j.wrapping_sub(1);
      }

      match Equality::from(i == j) {
        Equality::Equal => continue,
        Equality::Unequal => {}
      }

      let Ok(()) = self.merge_clusters(j..i.wrapping_add(1));

      {
        let t = *match self.info.font_record(i) {
          Ok(element) => element,
          Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
        };

        for idx in (0..i.wrapping_sub(j)).rev() {
          *match self.info.font_record_mut(
            (::core::num::Wrapping(idx) + ::core::num::Wrapping(j))
              .0
              .wrapping_add(1),
          ) {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          } = *match self
            .info
            .font_record((::core::num::Wrapping(idx) + ::core::num::Wrapping(j)).0)
          {
            Ok(element) => element,
            Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
          };
        }

        *match self.info.font_record_mut(j) {
          Ok(element) => element,
          Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
        } = t;
      }
    }

    Ok(())
  }

  pub fn set_cluster(
    info: &mut GlyphInfo,
    crate::arguments::ClusterFlags { cluster, mask }: crate::arguments::ClusterFlags,
  ) -> core::result::Result<(), Never> {
    match Equality::from(info.cluster == cluster) {
      Equality::Unequal => {
        info.mask = (info.mask & !GlyphFlags::DEFINED_BITS) | (mask & GlyphFlags::DEFINED_BITS);
      }
      Equality::Equal => {}
    }

    info.cluster = cluster;

    Ok(())
  }

  pub(crate) fn enter(&mut self) -> core::result::Result<(), Never> {
    self.serial = 0;
    self.scratch_flags = HB_BUFFER_SCRATCH_FLAG_DEFAULT;

    match self.len.checked_mul(hb_buffer_t::MAX_LEN_FACTOR) {
      Some(len) => {
        self.max_len = len.max(hb_buffer_t::MAX_LEN_MIN);
      }
      None => {}
    }

    self.max_ops = match i32::try_from(self.len) {
      Ok(len) => len
        .checked_mul(hb_buffer_t::MAX_OPS_FACTOR)
        .map_or(hb_buffer_t::MAX_OPS_DEFAULT, |ops| {
          ops.max(hb_buffer_t::MAX_OPS_MIN)
        }),
      Err(_out_of_range) => hb_buffer_t::MAX_OPS_DEFAULT,
    };

    Ok(())
  }

  pub(crate) fn leave(&mut self) -> core::result::Result<(), Never> {
    self.max_len = hb_buffer_t::MAX_LEN_DEFAULT;
    self.max_ops = hb_buffer_t::MAX_OPS_DEFAULT;
    self.serial = 0;

    Ok(())
  }

  #[must_use]
  fn _infos_find_min_cluster(
    &self,
    info: &[GlyphInfo],
    core::ops::Range { start, end }: core::ops::Range<u64>,
    cluster: Option<u32>,
  ) -> core::result::Result<u32, Never> {
    let limit = match cluster {
      Some(existing) => existing,
      None => u32::MAX,
    };
    let Ok(range) = console_core_number_conversion::indices(start..end);
    let slice = match info.get(range) {
      Some(items) => items,
      None => return Ok(limit),
    };

    self.finish_slice(limit, slice)
  }

  fn finish_slice(&self, limit: u32, slice: &[GlyphInfo]) -> core::result::Result<u32, Never> {
    match self.cluster_level {
      HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS => Ok(
        slice
          .iter()
          .fold(limit, |lowest, glyph| lowest.min(glyph.cluster)),
      ),
      _ => match slice {
        [] => Ok(limit),
        [only] => Ok(limit.min(only.cluster)),
        [first, .., last] => Ok(limit.min(first.cluster).min(last.cluster)),
      },
    }
  }

  #[inline(always)]
  fn _infos_set_glyph_flags(
    &mut self,
    glyph_source: GlyphSource,
    core::ops::Range { start, end }: core::ops::Range<u64>,
    crate::arguments::ClusterFlags { cluster, mask }: crate::arguments::ClusterFlags,
  ) -> core::result::Result<(), Never> {
    match self.infos_set_glyph_flags_checked(
      glyph_source,
      core::ops::Range { start, end },
      crate::arguments::ClusterFlags { cluster, mask },
    ) {
      Ok(()) => Ok(()),
      Err(limit) => self.record_limit(limit),
    }
  }

  fn infos_set_glyph_flags_checked(
    &mut self,
    glyph_source: GlyphSource,
    core::ops::Range { start, end }: core::ops::Range<u64>,
    crate::arguments::ClusterFlags { cluster, mask }: crate::arguments::ClusterFlags,
  ) -> Result<(), crate::BufferLimit> {
    let out_info = matches!(glyph_source, GlyphSource::Output);

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(start),
      &::core::convert::identity(end),
    ) {
      ::core::cmp::Ordering::Equal => return Ok(()),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {}
    }

    let cluster_level = self.cluster_level;

    let infos = match Flag::from(out_info) {
      Flag::Set => {
        let Ok(explicit_value) = self.out_info_mut();
        explicit_value
      }
      Flag::Clear => self.info.as_mut_slice(),
    };

    let glyph_start = infos.glyph_record(start)?;
    let cluster_first = glyph_start.cluster;
    let glyph_2 = infos.glyph_record(end.wrapping_sub(1))?;
    let cluster_last = glyph_2.cluster;

    let cluster_level_alternatives =
      match Alternatives::from(cluster_level == HB_BUFFER_CLUSTER_LEVEL_CHARACTERS) {
        Alternatives::Any => Alternatives::Any,
        Alternatives::None => {
          Alternatives::from(![&cluster_first, &cluster_last].contains(&&cluster))
        }
      };

    match cluster_level_alternatives {
      Alternatives::Any => {
        let Ok(indices) = console_core_number_conversion::indices(start..end);

        let glyphs = infos
          .get_mut(indices)
          .ok_or(crate::BufferLimit::GlyphIndex)?;

        for info in glyphs {
          match Equality::from(info.cluster == cluster) {
            Equality::Unequal => {
              info.mask |= mask;
            }
            Equality::Equal => {}
          }
        }

        return Ok(());
      }
      Alternatives::None => {}
    }

    match Equality::from(cluster == cluster_first) {
      Equality::Equal => {
        let mut i = end;

        let start_steps = start..i;

        for _start_step in start_steps {
          let glyph_3 = infos.glyph_record(i.wrapping_sub(1))?;

          match Requirements::from(glyph_3.cluster != cluster_first) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          let glyph_4 = infos.glyph_record(i.wrapping_sub(1))?;

          match Equality::from(cluster == glyph_4.cluster) {
            Equality::Unequal => {
              let glyph_5 = infos.glyph_record_mut(i.wrapping_sub(1))?;
              glyph_5.mask |= mask;
            }
            Equality::Equal => {}
          }

          i = i.wrapping_sub(1);
        }
      }
      Equality::Unequal => {
        let mut i = start;

        let i_steps = i..end;

        for _i_step in i_steps {
          let glyph_i = infos.glyph_record(i)?;

          match Requirements::from(glyph_i.cluster != cluster_last) {
            Requirements::Met => {}
            Requirements::Unmet => break,
          }

          let glyph_i_2 = infos.glyph_record(i)?;

          match Equality::from(cluster == glyph_i_2.cluster) {
            Equality::Unequal => {
              let glyph_i_3 = infos.glyph_record_mut(i)?;
              glyph_i_3.mask |= mask;
            }
            Equality::Equal => {}
          }

          i = i.wrapping_add(1);
        }
      }
    }

    Ok(())
  }

  #[doc = " Checks that buffer contains no elements."]
  #[must_use]
  pub fn is_empty(&self) -> core::result::Result<crate::explicit_answers::Emptiness, Never> {
    crate::explicit_answers::Emptiness::of_count(self.len)
  }

  fn push_str(&mut self, text: &str) -> core::result::Result<(), Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(text.chars().count());

    match self.ensure(self.len.wrapping_add(fixed_index)) {
      Err(_limit_recorded_in_buffer) => return Ok(()),
      Ok(()) => {}
    }

    for (i, c) in text.char_indices() {
      *match self.info.font_record_mut(self.len) {
        Ok(element) => element,
        Err(_out_of_bounds) => return self.record_limit(crate::BufferLimit::GlyphIndex),
      } = GlyphInfo {
        glyph_id: <u32 as ::core::convert::From<char>>::from(c),
        cluster: ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(i);
          migrated_value
        }),
        ..GlyphInfo::default()
      };
      self.len = self.len.wrapping_add(1);
    }

    Ok(())
  }

  fn set_context(
    &mut self,
    side: ContextSide,
    codepoints: impl Iterator<Item = Codepoint>,
  ) -> Result<(), Never> {
    let [before, after] = &mut self.context;
    let [before_len, after_len] = &mut self.context_len;
    let (slots, length) = match side {
      ContextSide::Before => (before, before_len),
      ContextSide::After => (after, after_len),
    };
    *length = 0;

    for (slot, codepoint) in slots.iter_mut().zip(codepoints) {
      *slot = codepoint;
      *length = length.within_limits_add(1);
    }

    Ok(())
  }

  fn set_pre_context(&mut self, text: &str) -> Result<(), Never> {
    self.set_context(ContextSide::Before, text.chars().rev().map(Codepoint::from))
  }

  fn set_pre_context_codepoints(&mut self, codepoints: &[u32]) -> Result<(), Never> {
    self.set_context(ContextSide::Before, codepoints.iter().copied())
  }

  fn set_post_context(&mut self, text: &str) -> Result<(), Never> {
    self.set_context(ContextSide::After, text.chars().map(Codepoint::from))
  }

  fn set_post_context_codepoints(&mut self, codepoints: &[u32]) -> Result<(), Never> {
    self.set_context(ContextSide::After, codepoints.iter().copied())
  }

  #[must_use]
  pub fn take_syllable(&self, cursor: &mut u64) -> Result<Option<core::ops::Range<u64>>, Never> {
    let start = *cursor;
    let Ok(range) = console_core_number_conversion::indices(start..self.len);
    let (syllable, rest) = match self.info.get(range) {
      Some([first, rest @ ..]) => (first.layout.syllable, rest),
      Some([]) | None => return Ok(None),
    };
    let Ok(additional) = console_core_number_conversion::fixed_index(
      rest
        .iter()
        .take_while(|glyph| glyph.layout.syllable == syllable)
        .count(),
    );

    *cursor = start.within_limits_add(1).within_limits_add(additional);
    Ok(Some(start..*cursor))
  }

  #[inline]
  pub fn allocate_lig_id(&mut self) -> core::result::Result<u8, Never> {
    let Ok(serial) = self.next_serial();
    Ok(match serial & 7 {
      0 => {
        let Ok(next) = self.next_serial();
        next & 7
      }
      id => id,
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "bitflags generates the flag accessors and fixes their return types"
  )
)]
mod unicode_props {
  bitflags::bitflags! {
      #[derive(Default, Debug, Clone, Copy)]
      pub struct UnicodeProps: u16 {
          const GENERAL_CATEGORY  = 0x001F;
          const IGNORABLE         = 0x0020;

          const HIDDEN            = 0x0040;
          const CONTINUATION      = 0x0080;


          const CF_ZWJ            = 0x0100;
          const CF_ZWNJ           = 0x0200;
          const CF_VS             = 0x0400;
          const CF_AAT_DELETED    = 0x0800;
      }
  }
}

pub use unicode_props::UnicodeProps;

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "bitflags generates the flag accessors and fixes their return types"
  )
)]
mod glyph_props_flags {
  bitflags::bitflags! {
      #[derive(Default, Debug, Clone, Copy)]
      pub struct GlyphPropsFlags: u16 {

          const BASE_GLYPH    = 0x02;
          const LIGATURE      = 0x04;
          const MARK          = 0x08;
          const CLASS_MASK    = Self::BASE_GLYPH.bits() | Self::LIGATURE.bits() | Self::MARK.bits();


          const SUBSTITUTED   = 0x10;
          const LIGATED       = 0x20;
          const MULTIPLIED    = 0x40;

          const PRESERVE      = Self::SUBSTITUTED.bits() | Self::LIGATED.bits() | Self::MULTIPLIED.bits();
      }
  }
}

pub use glyph_props_flags::GlyphPropsFlags;

pub type hb_buffer_scratch_flags_t = u32;
pub const HB_BUFFER_SCRATCH_FLAG_DEFAULT: u32 = 0x0000_0000;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_FRACTION_SLASH: u32 = 0x0000_0001;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_DEFAULT_IGNORABLES: u32 = 0x0000_0002;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_SPACE_FALLBACK: u32 = 0x0000_0004;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_GPOS_ATTACHMENT: u32 = 0x0000_0008;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_CGJ: u32 = 0x0000_0010;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_BROKEN_SYLLABLE: u32 = 0x0000_0020;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_VARIATION_SELECTOR_FALLBACK: u32 = 0x0000_0040;
pub const HB_BUFFER_SCRATCH_FLAG_HAS_CONTINUATIONS: u32 = 0x0000_0080;

pub const HB_BUFFER_SCRATCH_FLAG_SHAPER0: u32 = 0x0100_0000;

#[doc = " A buffer that contains an input string ready for shaping."]
pub struct UnicodeBuffer(pub(crate) hb_buffer_t);

impl UnicodeBuffer {
  #[doc = " Create a new `UnicodeBuffer`."]
  #[inline]
  #[must_use]
  pub fn new() -> core::result::Result<UnicodeBuffer, Never> {
    Ok(UnicodeBuffer({
      let Ok(explicit_value) = hb_buffer_t::new();
      explicit_value
    }))
  }

  #[doc = " Reports the first limit reached since this buffer was cleared."]
  pub fn state(&self) -> Result<BufferState, Never> {
    let Ok(explicit_value) = self.0.state();

    Ok(explicit_value)
  }

  #[doc = " Returns the length of the data of the buffer."]
  #[doc = ""]
  #[doc = " This corresponds to the number of unicode codepoints contained in the"]
  #[doc = " buffer."]
  #[inline]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    Never,
  > {
    console_core_number_conversion::index(self.0.len)
  }

  #[doc = " Ensures that the buffer can hold at least `size` codepoints."]
  pub fn reserve(
    &mut self,
    size: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> Result<(), BufferLimit> {
    let Ok(count) = console_core_number_conversion::fixed_index(size);
    self.0.ensure(count)
  }

  #[doc = " Returns `true` if the buffer contains no elements."]
  #[inline]
  #[must_use]
  pub fn is_empty(&self) -> core::result::Result<crate::explicit_answers::Emptiness, Never> {
    self.0.is_empty()
  }

  #[doc = " Pushes a string to a buffer."]
  #[inline]
  pub fn push_str(&mut self, str: &str) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.push_str(str);

    Ok(())
  }

  #[doc = " Sets the pre-context for this buffer."]
  #[inline]
  pub fn set_pre_context(&mut self, str: &str) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.set_pre_context(str);

    Ok(())
  }

  #[doc = " Sets the pre-context for this buffer from codepoints."]
  #[doc = ""]
  #[doc = " The input is expected to be the Unicode codepoints in reverse order."]
  #[doc = " This matches HarfBuzz's internal storage of pre-context, and serves"]
  #[doc = " as a low-overhead method to pass pre-context from HarfBuzz-HarfRust."]
  #[inline]
  pub fn set_pre_context_codepoints(
    &mut self,
    codepoints: &[u32],
  ) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.set_pre_context_codepoints(codepoints);

    Ok(())
  }

  #[doc = " Sets the post-context for this buffer."]
  #[inline]
  pub fn set_post_context(&mut self, str: &str) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.set_post_context(str);

    Ok(())
  }

  #[doc = " Sets the post-context for this buffer from codepoints."]
  #[inline]
  pub fn set_post_context_codepoints(
    &mut self,
    codepoints: &[u32],
  ) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.set_post_context_codepoints(codepoints);

    Ok(())
  }

  #[doc = " Appends glyph infos to a buffer."]
  #[inline]
  pub fn push_glyph_infos(&mut self, infos: &[GlyphInfo]) -> Result<(), BufferLimit> {
    let Ok(len) = console_core_number_conversion::fixed_index(infos.len());
    let end = self.0.len.checked_add(len).ok_or(BufferLimit::Length)?;
    self.0.ensure(end)?;
    let Ok(range) = console_core_number_conversion::indices(self.0.len..end);
    let slots = self.0.info.get_mut(range).ok_or(BufferLimit::GlyphIndex)?;

    for (slot, &info) in slots.iter_mut().zip(infos) {
      *slot = info;
    }

    self.0.len = end;
    Ok(())
  }

  #[doc = " Appends a character to a buffer with the given cluster value."]
  #[inline]
  pub fn add(&mut self, codepoint: char, cluster: u32) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.add(crate::arguments::ClusterInput {
      codepoint: <u32 as ::core::convert::From<char>>::from(codepoint),
      cluster,
    });
    *{
      let [_, _explicit_part, ..] = &mut self.0.context_len;
      _explicit_part
    } = 0;

    Ok(())
  }

  #[doc = " Set the text direction of the `Buffer`'s contents."]
  #[inline]
  pub fn set_direction(&mut self, direction: Direction) -> core::result::Result<(), Never> {
    self.0.direction = direction;

    Ok(())
  }

  #[doc = " Returns the `Buffer`'s text direction."]
  #[inline]
  #[must_use]
  pub fn direction(&self) -> core::result::Result<Direction, Never> {
    Ok(self.0.direction)
  }

  #[doc = " Set the script from an ISO15924 tag."]
  #[inline]
  pub fn set_script(&mut self, script: Script) -> core::result::Result<(), Never> {
    self.0.script = Some(script);

    Ok(())
  }

  #[doc = " Get the ISO15924 script tag."]
  #[must_use]
  pub fn script(&self) -> core::result::Result<Script, Never> {
    Ok(match self.0.script {
      Some(option_value) => option_value,
      None => script::UNKNOWN,
    })
  }

  #[doc = " Set the buffer language."]
  #[inline]
  pub fn set_language(&mut self, lang: Language) -> core::result::Result<(), Never> {
    self.0.language = Some(lang);

    Ok(())
  }

  #[doc = " Set the glyph value to replace not-found variation-selector characters with."]
  #[inline]
  pub fn set_not_found_variation_selector_glyph(
    &mut self,
    glyph: u32,
  ) -> core::result::Result<(), Never> {
    self.0.not_found_variation_selector = Some(glyph);

    Ok(())
  }

  #[doc = " Get the buffer language."]
  #[inline]
  #[must_use]
  pub fn language(&self) -> core::result::Result<Option<Language>, Never> {
    Ok(self.0.language.clone())
  }

  #[doc = " Guess the segment properties (direction, language, script) for the"]
  #[doc = " current buffer."]
  #[inline]
  pub fn guess_segment_properties(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.guess_segment_properties();

    Ok(())
  }

  #[doc = " Set the flags for this buffer."]
  #[inline]
  pub fn set_flags(&mut self, flags: BufferFlags) -> core::result::Result<(), Never> {
    self.0.flags = flags;

    Ok(())
  }

  #[doc = " Get the flags for this buffer."]
  #[inline]
  #[must_use]
  pub fn flags(&self) -> core::result::Result<BufferFlags, Never> {
    Ok(self.0.flags)
  }

  #[doc = " Set the cluster level of the buffer."]
  #[inline]
  pub fn set_cluster_level(
    &mut self,
    cluster_level: BufferClusterLevel,
  ) -> core::result::Result<(), Never> {
    self.0.cluster_level = match cluster_level {
      BufferClusterLevel::MonotoneGraphemes => HB_BUFFER_CLUSTER_LEVEL_MONOTONE_GRAPHEMES,
      BufferClusterLevel::MonotoneCharacters => HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS,
      BufferClusterLevel::Characters => HB_BUFFER_CLUSTER_LEVEL_CHARACTERS,
      BufferClusterLevel::Graphemes => HB_BUFFER_CLUSTER_LEVEL_GRAPHEMES,
    };
    Ok(())
  }

  #[doc = " Retrieve the cluster level of the buffer."]
  #[inline]
  #[must_use]
  pub fn cluster_level(&self) -> core::result::Result<BufferClusterLevel, Never> {
    Ok(match self.0.cluster_level {
      HB_BUFFER_CLUSTER_LEVEL_MONOTONE_GRAPHEMES => BufferClusterLevel::MonotoneGraphemes,
      HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS => BufferClusterLevel::MonotoneCharacters,
      HB_BUFFER_CLUSTER_LEVEL_CHARACTERS => BufferClusterLevel::Characters,
      HB_BUFFER_CLUSTER_LEVEL_GRAPHEMES => BufferClusterLevel::Graphemes,
      _ => BufferClusterLevel::MonotoneGraphemes,
    })
  }

  #[doc = " Resets clusters."]
  #[inline]
  pub fn reset_clusters(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.reset_clusters();

    Ok(())
  }

  #[doc = " Clear the contents of the buffer."]
  #[inline]
  pub fn clear(&mut self) -> core::result::Result<(), Never> {
    let Ok(()) = self.0.clear();

    Ok(())
  }
}

impl core::fmt::Debug for UnicodeBuffer {
  fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    fmt
      .debug_struct("UnicodeBuffer")
      .field(
        "direction",
        &({
          let Ok(explicit_value) = self.direction();
          explicit_value
        }),
      )
      .field(
        "language",
        &({
          let Ok(explicit_value) = self.language();
          explicit_value
        }),
      )
      .field(
        "script",
        &({
          let Ok(explicit_value) = self.script();
          explicit_value
        }),
      )
      .field(
        "cluster_level",
        &({
          let Ok(explicit_value) = self.cluster_level();
          explicit_value
        }),
      )
      .finish()
  }
}

impl Default for UnicodeBuffer {
  fn default() -> UnicodeBuffer {
    let Ok(explicit_value) = UnicodeBuffer::new();
    explicit_value
  }
}

#[doc = " A buffer that contains the results of the shaping process."]
pub struct GlyphBuffer(pub(crate) hb_buffer_t);

impl GlyphBuffer {
  pub(crate) fn failed(input: UnicodeBuffer, reason: BufferLimit) -> Result<Self, Never> {
    let mut buffer = input.0;
    let Ok(()) = buffer.record_limit(reason);
    buffer.len = 0;
    Ok(Self(buffer))
  }

  #[doc = " Reports whether a shaping limit was reached while producing these glyphs."]
  pub fn state(&self) -> Result<BufferState, Never> {
    let Ok(explicit_value) = self.0.state();

    Ok(explicit_value)
  }

  #[doc = " Returns the length of the data of the buffer."]
  #[doc = ""]
  #[doc = " When called before shaping this is the number of unicode codepoints"]
  #[doc = " contained in the buffer. When called after shaping it returns the number"]
  #[doc = " of glyphs stored."]
  #[inline]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    Never,
  > {
    console_core_number_conversion::index(self.0.len)
  }

  #[doc = " Returns `true` if the buffer contains no elements."]
  #[inline]
  #[must_use]
  pub fn is_empty(&self) -> core::result::Result<crate::explicit_answers::Emptiness, Never> {
    self.0.is_empty()
  }

  fn glyph_slice<'a, T>(&self, entries: &'a [T]) -> Result<&'a [T], Never> {
    let Ok(range) = console_core_number_conversion::indices_to(..self.0.len);

    Ok(match entries.get(range) {
      Some(glyphs) => glyphs,
      None => &[],
    })
  }

  #[doc = " Get the glyph infos."]
  #[inline]
  #[must_use]
  pub fn glyph_infos(&self) -> core::result::Result<&[GlyphInfo], Never> {
    self.glyph_slice(&self.0.info)
  }

  #[doc = " Get the glyph positions."]
  #[inline]
  #[must_use]
  pub fn glyph_positions(&self) -> core::result::Result<&[GlyphPosition], Never> {
    self.glyph_slice(&self.0.pos)
  }

  #[doc = " Clears the content of the glyph buffer and returns an empty"]
  #[doc = " `UnicodeBuffer` reusing the existing allocation."]
  #[inline]
  #[must_use]
  pub fn clear(mut self) -> core::result::Result<UnicodeBuffer, Never> {
    let Ok(()) = self.0.clear();

    Ok(UnicodeBuffer(self.0))
  }

  #[doc = " Converts the glyph buffer content into a string."]
  #[must_use]
  pub fn serialize(
    &self,
    font: &impl SerializerFont,
    flags: SerializeFlags,
  ) -> core::result::Result<String, Never> {
    Ok(match self.serialize_impl(font, flags) {
      Ok(value) => value,
      Err(_formatting_failure) => Default::default(),
    })
  }

  pub(crate) fn serialize_impl(
    &self,
    font: &impl SerializerFont,
    flags: SerializeFlags,
  ) -> Result<String, core::fmt::Error> {
    use core::fmt::Write;

    let mut s = String::with_capacity(64);

    let Ok(info) = self.glyph_infos();
    let Ok(pos) = self.glyph_positions();
    let mut x = 0;
    let mut y = 0;
    let names = font.glyph_names();
    let glyph_metrics = match flags.includes(SerializeFlags::GLYPH_EXTENTS) {
      Ok(Membership::Included) => Some(font.glyph_metrics()),
      Ok(Membership::Excluded) => None,
    };

    for (info_2, pos_2) in info.iter().zip(pos) {
      s.push(
        match crate::explicit_answers::Emptiness::from(s.is_empty()) {
          crate::explicit_answers::Emptiness::Empty => '[',
          crate::explicit_answers::Emptiness::NonEmpty => '|',
        },
      );

      match flags.includes(SerializeFlags::NO_GLYPH_NAMES) {
        Ok(Membership::Excluded) => {
          let Ok(explicit_value) = names.get({
            let Ok(info_2_as_glyph) = info_2.as_glyph();
            let Ok(value) = info_2_as_glyph.to_u32();
            value
          });

          match explicit_value {
            Some(name) => s.push_str(name),
            None => write!(&mut s, "gid{}", info_2.glyph_id)?,
          }
        }
        Ok(Membership::Included) => {
          write!(&mut s, "{}", info_2.glyph_id)?;
        }
      }

      match flags.includes(SerializeFlags::NO_CLUSTERS) {
        Ok(Membership::Excluded) => {
          write!(&mut s, "={}", info_2.cluster)?;
        }
        Ok(Membership::Included) => {}
      }

      match flags.includes(SerializeFlags::NO_POSITIONS) {
        Ok(Membership::Excluded) => {
          let wrapping_add_alternatives =
            match Alternatives::from(i32::wrapping_add(x, pos_2.x_offset) != 0) {
              Alternatives::Any => Alternatives::Any,
              Alternatives::None => Alternatives::from(i32::wrapping_add(y, pos_2.y_offset) != 0),
            };

          match wrapping_add_alternatives {
            Alternatives::Any => {
              write!(
                &mut s,
                "@{},{}",
                i32::wrapping_add(x, pos_2.x_offset),
                i32::wrapping_add(y, pos_2.y_offset)
              )?;
            }
            Alternatives::None => {}
          }

          match flags.includes(SerializeFlags::NO_ADVANCES) {
            Ok(Membership::Excluded) => {
              write_advances(&mut s, pos_2)?;
            }
            Ok(Membership::Included) => {}
          }
        }
        Ok(Membership::Included) => {}
      }

      match flags.includes(SerializeFlags::GLYPH_FLAGS) {
        Ok(Membership::Included) => {
          match Equality::from(info_2.mask & GlyphFlags::DEFINED_BITS == 0) {
            Equality::Unequal => {
              write!(&mut s, "#{:X}", info_2.mask & GlyphFlags::DEFINED_BITS)?;
            }
            Equality::Equal => {}
          }
        }
        Ok(Membership::Excluded) => {}
      }

      match &glyph_metrics {
        Some(metrics) => {
          let Ok(glyph) = info_2.as_glyph();
          let Ok(measured) = metrics.extents(glyph, font.coords());
          let extents = {
            let Ok(glyph_extents) = Self::serialize_impl_measured(measured);
            glyph_extents
          };
          write!(
            &mut s,
            "<{},{},{},{}>",
            extents.x_bearing, extents.y_bearing, extents.width, extents.height
          )?;
        }
        None => {}
      }

      match flags.includes(SerializeFlags::NO_ADVANCES) {
        Ok(Membership::Included) => {
          x = i32::wrapping_add(x, pos_2.x_advance);
          y = i32::wrapping_add(y, pos_2.y_advance);
        }
        Ok(Membership::Excluded) => {}
      }
    }

    match crate::explicit_answers::Emptiness::from(s.is_empty()) {
      crate::explicit_answers::Emptiness::NonEmpty => {
        s.push(']');
      }
      crate::explicit_answers::Emptiness::Empty => {}
    }

    Ok(s)
  }

  fn serialize_impl_measured(
    measured: Option<crate::hb::face::GlyphExtents>,
  ) -> core::result::Result<crate::hb::face::GlyphExtents, Never> {
    Ok(match measured {
      Some(found) => found,
      None => Default::default(),
    })
  }
}

pub trait SerializerFont {
  fn coords(&self) -> &[F2Dot14];

  fn glyph_names(&self) -> GlyphNames<'_>;

  fn glyph_metrics(&self) -> GlyphMetrics<'_>;
}

impl SerializerFont for crate::Shaper<'_> {
  fn coords(&self) -> &[F2Dot14] {
    let Ok(explicit_value) = self.coords();
    explicit_value
  }

  fn glyph_names(&self) -> GlyphNames<'_> {
    let Ok(explicit_value) = crate::Shaper::glyph_names(self);
    explicit_value
  }

  fn glyph_metrics(&self) -> GlyphMetrics<'_> {
    let Ok(explicit_value) = crate::Shaper::glyph_metrics(self);
    explicit_value
  }
}

impl SerializerFont for crate::font::FontInstance {
  fn coords(&self) -> &[F2Dot14] {
    self.normalized_coords()
  }

  fn glyph_names(&self) -> GlyphNames<'_> {
    let Ok(explicit_value) = GlyphNames::from_tables(&self.tables());
    explicit_value
  }

  fn glyph_metrics(&self) -> GlyphMetrics<'_> {
    let Ok(table_ranges) = TableRanges::from_tables(&self.tables());
    let metrics = BasicFontMetrics {
      num_glyphs: table_ranges.num_glyphs,
      units_per_em: table_ranges.units_per_em,
      ascent: table_ranges.ascent,
      descent: table_ranges.descent,
    };

    {
      let Ok(explicit_value) = GlyphMetrics::from_tables(&self.tables(), &metrics);
      explicit_value
    }
  }
}

impl core::fmt::Debug for GlyphBuffer {
  fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    fmt
      .debug_struct("GlyphBuffer")
      .field(
        "glyph_positions",
        &({
          let Ok(explicit_value) = self.glyph_positions();
          explicit_value
        }),
      )
      .field(
        "glyph_infos",
        &({
          let Ok(explicit_value) = self.glyph_infos();
          explicit_value
        }),
      )
      .finish()
  }
}

fn ignorable_properties(
  u: u32,
  scratch_flags: &mut u32,
) -> Result<u16, console_core_never::Never> {
  let mut props = 0;

  props |= UnicodeProps::IGNORABLE.bits();
  *scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_DEFAULT_IGNORABLES;

  match u {
    0x200C => props |= UnicodeProps::CF_ZWNJ.bits(),
    0x200D => props |= UnicodeProps::CF_ZWJ.bits(),

    0x180B..=0x180D | 0x180F => props |= UnicodeProps::HIDDEN.bits(),

    0xE0020..=0xE007F => props |= UnicodeProps::HIDDEN.bits(),

    0x034F => {
      props |= UnicodeProps::HIDDEN.bits();
      *scratch_flags |= HB_BUFFER_SCRATCH_FLAG_HAS_CGJ;
    }

    _ => {}
  }

  Ok(props)
}

pub(crate) fn move_last_to_front(
  info: &mut [GlyphInfo],
  span: core::ops::Range<u64>,
) -> Result<(), BufferLimit> {
  let Ok(indices) = console_core_number_conversion::indices(span);
  let glyphs = info.get_mut(indices).ok_or(BufferLimit::GlyphIndex)?;
  let (last, preceding) = glyphs.split_last_mut().ok_or(BufferLimit::GlyphIndex)?;

  for item in preceding.iter_mut() {
    core::mem::swap(last, item);
  }

  Ok(())
}

impl hb_buffer_t {
  fn merge_preceding(
    glyphs: &mut [GlyphInfo],
    end: u64,
    flags: crate::arguments::ClusterFlags,
  ) -> Result<(), crate::BufferLimit> {
    let prev = glyphs.glyph_record(end.wrapping_sub(1))?;
    let old = prev.cluster;

    match LowerBound::from(flags.cluster < old) {
      LowerBound::NotBelow => return Ok(()),
      LowerBound::Below => {}
    }

    Self::merge_preceding_with_old(glyphs, end, flags, old)
  }

  fn merge_preceding_with_old(
    glyphs: &mut [GlyphInfo],
    end: u64,
    flags: crate::arguments::ClusterFlags,
    old: u32,
  ) -> Result<(), crate::BufferLimit> {
    for k in (0..end).rev() {
      let info = glyphs.glyph_record_mut(k)?;

      match Requirements::from(info.cluster == old) {
        Requirements::Met => {}
        Requirements::Unmet => break,
      }

      let Ok(()) = Self::set_cluster(
        info,
        crate::arguments::ClusterFlags {
          cluster: flags.cluster,
          mask: flags.mask,
        },
      );
    }

    Ok(())
  }
}

fn write_advances(s: &mut String, pos_2: &GlyphPosition) -> Result<(), core::fmt::Error> {
  use core::fmt::Write;
  write!(s, "+{}", pos_2.x_advance)?;

  match pos_2.y_advance {
    0 => {}
    _ => {
      write!(s, ",{}", pos_2.y_advance)?;
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn an_unusable_plan_cannot_expose_unicode_as_shaped_glyphs() {
    let Ok(mut input) = UnicodeBuffer::new();
    let Ok(()) = input.add('a', 0);
    let Ok(output) = GlyphBuffer::failed(input, BufferLimit::InvalidPlan);
    assert_eq!(
      output.state(),
      Ok(BufferState::Failed(BufferLimit::InvalidPlan))
    );
    let Ok(glyphs) = output.glyph_infos();
    assert!(glyphs.is_empty());
  }

  #[test]
  fn constrained_vowels_get_one_dotted_circle_before_the_last_scalar() {
    use crate::hb::ot_shaper_vowel_constraints::preprocess_text_vowel_constraints;
    use crate::script;

    for (script, input, expected) in [
      (script::DEVANAGARI, "र्\u{907}", "र्◌\u{907}"),
      (script::DEVANAGARI, "र्", "र्"),
      (script::TAMIL, "\u{b85}\u{bc2}", "\u{b85}◌\u{bc2}"),
    ] {
      for flags in [
        BufferFlags::empty(),
        BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE,
      ] {
        let Ok(mut buffer) = UnicodeBuffer::new();
        let Ok(()) = buffer.set_flags(flags);
        let Ok(()) = buffer.set_script(script);

        for ch in input.chars() {
          let Ok(()) = buffer.add(ch, 0);
        }

        let Ok(()) = preprocess_text_vowel_constraints(&mut buffer.0);
        let output = GlyphBuffer(buffer.0);
        let Ok(glyphs) = output.glyph_infos();
        let want = match flags.includes(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE) {
          Ok(Membership::Included) => input,
          Ok(Membership::Excluded) => expected,
        };
        assert!(
          glyphs
            .iter()
            .map(|glyph| glyph.glyph_id)
            .eq(want.chars().map(u32::from))
        );
      }
    }
  }

  #[test]
  fn buffer_limit_is_retained_until_clear() {
    let Ok(mut buffer) = UnicodeBuffer::new();
    assert_eq!(
      buffer.reserve({
        let Ok(size) = console_core_number_conversion::index(
          hb_buffer_t::MAX_LEN_DEFAULT.within_limits_add(1),
        );
        size
      }),
      Err(BufferLimit::Length)
    );
    let Ok(()) = buffer.0.record_limit(BufferLimit::Operations);
    assert_eq!(buffer.state(), Ok(BufferState::Failed(BufferLimit::Length)));

    let Ok(()) = buffer.clear();
    assert_eq!(buffer.state(), Ok(BufferState::Ready));
  }
}
