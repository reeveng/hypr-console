//! Named inputs for operations on font tables and glyphs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheMapping {
  pub key: u32,
  pub value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClusterFlags {
  pub cluster: u32,
  pub mask: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClusterInput {
  pub codepoint: u32,
  pub cluster: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Composition {
  pub base: u32,
  pub next: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DigestRange {
  pub first: u32,
  pub last: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DottedCircle {
  pub broken_syllable_type: u8,
  pub dottedcircle_category: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FeatureOptions {
  pub flags: u32,
  pub value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FeatureSelectors {
  pub aat_feature_type: u8,
  pub selector_to_enable: u8,
  pub selector_to_disable: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FlagRange {
  pub first: u32,
  pub last: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlyphCounts {
  pub num_in: u64,
  pub num_out: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlyphScale {
  pub scale: i32,
  pub upem: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LayoutTableSizes {
  pub gdef_len: u32,
  pub gsub_len: u32,
  pub gpos_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LigatureInput {
  pub count: u64,
  pub match_end: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LigatureProperties {
  pub lig_id: u8,
  pub lig_num_comps: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LookupInput {
  pub input_len: u64,
  pub match_end: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkAttachment {
  pub lig_id: u8,
  pub lig_comp: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MaskUpdate {
  pub value: u32,
  pub mask: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MatchPosition {
  pub idx: u64,
  pub position: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MorphTableSizes {
  pub morx_len: u32,
  pub gsub_len: u32,
  pub gdef_len: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackedFields {
  pub high: u32,
  pub middle: u32,
  pub low: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThaiFallback {
  pub unicode: u16,
  pub win_pua: u16,
  pub mac_pua: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "A Unicode base character and its variation selector."]
pub struct VariationGlyph {
  #[doc = "Unicode scalar value of the base character."]
  pub codepoint: u32,
  #[doc = "Unicode variation selector following the base."]
  pub selector: u32,
}
