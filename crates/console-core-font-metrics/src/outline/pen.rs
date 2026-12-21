//! Types for collecting the output when drawing a glyph outline.

pub use console_core_font_reading::model::pen::{
  ControlBoundsPen, NullPen, OutlinePen, PathElement, SvgPen,
};

#[doc = " Style for path conversion."]
#[doc = ""]
#[doc = " The order to process points in a glyf point stream is ambiguous when the"]
#[doc = " first point is off-curve. Major implementations differ. Which one would"]
#[doc = " you like to match?"]
#[doc = ""]
#[doc = " **If you add a new one make sure to update the fuzzer.**"]
#[derive(Debug, Default, Copy, Clone)]
pub enum PathStyle {
  #[doc = " If the first point is off-curve, check if the last is on-curve"]
  #[doc = " If it is, start there. If it isn't, start at the implied midpoint"]
  #[doc = " between first and last."]
  #[default]
  FreeType,
  #[doc = " If the first point is off-curve, check if the second is on-curve."]
  #[doc = " If it is, start there. If it isn't, start at the implied midpoint"]
  #[doc = " between first and second."]
  #[doc = ""]
  #[doc = " Matches hb-draw's interpretation of a point stream."]
  HarfBuzz,
}
