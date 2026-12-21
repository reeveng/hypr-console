//! Named inputs for operations on font tables and glyphs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc = "Dimensions of a decoded glyph mask in pixels."]
pub struct BitmapDimensions {
  pub width: u32,
  pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodepointRange {
  pub first: u32,
  pub last: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComponentDepth {
  pub component_depth: u64,
  pub recurse_depth: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContourSegment {
  pub first_ix: u64,
  pub last_ix: u64,
  pub contour_last: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CornerVectors {
  pub in_x: i32,
  pub in_y: i32,
  pub out_x: i32,
  pub out_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DesignConstant {
  pub units_per_em: i32,
  pub value: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectionVector {
  pub dx: i32,
  pub dy: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EdgeInterval {
  pub point_ix: u64,
  pub before_edge_ix: u64,
  pub after_edge_ix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EdgeReference {
  pub point_ix: u64,
  pub edge_ix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FixedQuotient {
  pub numerator: i32,
  pub denominator: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FixedScale {
  pub value: i32,
  pub multiplier: i32,
  pub divisor: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlyphVisit {
  pub glyph_ix: u64,
  pub nesting_depth: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PointInterpolation {
  pub p1_ix: u64,
  pub p2_ix: u64,
  pub ref1_ix: u64,
  pub ref2_ix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PointShift {
  pub p1_ix: u64,
  pub p2_ix: u64,
  pub ref_ix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentHeights {
  pub first: i32,
  pub last: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentLink {
  pub segment_ix: u64,
  pub edge_ix: u64,
}
