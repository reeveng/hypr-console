//! Distinct quantities at text layout boundaries.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollOffset(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineHeight(pub f32);

impl From<f32> for LineHeight {
  fn from(value: f32) -> Self {
    Self(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineHeightScale(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerticalPosition(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ByteIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorizontalOffset(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportedPosition(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnsupportedPosition(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunEnd(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorizontalPosition(pub f32);

impl From<f32> for HorizontalPosition {
  fn from(value: f32) -> Self {
    Self(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphWidth(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsedWidth(pub f32);

impl From<f32> for UsedWidth {
  fn from(value: f32) -> Self {
    Self(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvailableWidth(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlankCount(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordCount(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstWordIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstSpanIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanCount(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidthThreshold(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipsisWidth(pub f32);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineWidth(pub f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontSize(pub f32);

impl From<f32> for FontSize {
  fn from(value: f32) -> Self {
    Self(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleFactor(pub f32);

impl From<f32> for ScaleFactor {
  fn from(value: f32) -> Self {
    Self(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubpixelPosition(pub f32);

impl From<f32> for SubpixelPosition {
  fn from(value: f32) -> Self {
    Self(value)
  }
}
