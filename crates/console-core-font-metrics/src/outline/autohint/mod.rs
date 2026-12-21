//! Runtime autohinting support.

mod hint;
mod instance;
mod metrics;
mod outline;
mod recorder;
mod shape;
mod style;
mod topo;

pub use instance::GlyphStyles;
pub(crate) use instance::Instance;
pub use metrics::{
  BlueZones, Scale, ScaleFlags, ScaledAxisMetrics, ScaledBlue, ScaledStyleMetrics, ScaledWidth,
  UnscaledAxisMetrics, UnscaledBlue, UnscaledStyleMetrics, WidthMetrics,
};
pub use outline::Direction;
pub use recorder::{EdgeAction, EdgeHint, HintAction, PointAction, PointHint};
pub use style::{GlyphStyle, ScriptClass, ScriptGroup, StyleClass};
pub use style::{SCRIPT_CLASSES, STYLE_CLASSES};
pub use topo::{Axis, BlueProvenance, Dimension, Edge, Segment, TopoFlags};

use crate::outline::{DrawError, Target};
use crate::{FontRef, MetadataProvider};
use alloc::vec::Vec;
use console_core_font_reading::types::{F2Dot14, GlyphId};

#[doc = " Controls quirks for the different autohinters."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
enum QuirksMode {
  #[doc = " Just in time hinter; matches FreeType."]
  #[default]
  Jit,
  #[doc = " Ahead of time hinter; matches ttfautohint."]
  Aot,
}

#[doc = " Plan for hinting an outline."]
#[derive(Clone, Debug)]
pub struct HintPlan {
  hints: Vec<HintAction>,
  axes: [Option<Axis>; 2],
}

impl HintPlan {
  #[doc = " Creates a new hint plan."]
  pub fn new(
    font: &FontRef,
    coords: &[F2Dot14],
    ppem: crate::instance::PixelsPerEm,
    target: Target,
    glyph_id: GlyphId,
    glyph_style: GlyphStyle,
  ) -> Result<Self, DrawError> {
    let style_class = ({
      let Ok(explicit_value) = glyph_style.style_class();
      explicit_value
    })
    .ok_or(DrawError::GlyphNotFound(glyph_id))?;
    let outline_glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get(glyph_id);
      explicit_value
    })
    .ok_or(DrawError::GlyphNotFound(glyph_id))?;

    let shaper_mode =
      match crate::explicit_answers::Flag::from(cfg!(feature = "autohint_shaping")) {
        crate::explicit_answers::Flag::Set => shape::ShaperMode::BestEffort,
        crate::explicit_answers::Flag::Clear => shape::ShaperMode::Nominal,
      };
    let Ok(shaper) = shape::Shaper::new(font, shaper_mode);
    let Ok(metrics) =
      metrics::compute_unscaled_style_metrics(&shaper, coords, style_class, QuirksMode::Aot);

    let mut outline = outline::Outline::default();
    outline.fill(&outline_glyph, coords, QuirksMode::Aot)?;

    let Ok(scale) = metrics::Scale::new(
      ppem,
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
          let Ok(explicit_value) = outline_glyph.units_per_em();
          explicit_value
        });
        migrated_value
      },
      font.attributes().style,
      target,
      ({
        let Ok(explicit_value) = metrics.style_class();
        explicit_value
      })
      .script
      .group,
    );

    let mut recorder = recorder::HintsRecorder::default();
    let Ok(hinted_plan) = hint::hint_outline_with_recorder(
      &mut outline,
      &metrics,
      &scale,
      Some(glyph_style),
      &mut recorder,
    );

    Ok(Self {
      hints: recorder.actions,
      axes: hinted_plan.axes,
    })
  }

  #[doc = " Returns the collection of hinting actions."]
  #[must_use]
  pub fn actions(&self) -> core::result::Result<&[HintAction], console_core_never::Never> {
    Ok(&self.hints)
  }

  #[doc = " Returns the topological analysis of the horizontal axis."]
  #[must_use]
  pub fn horizontal_axis(
    &self,
  ) -> core::result::Result<Option<&Axis>, console_core_never::Never> {
    let [horizontal, _] = &self.axes;
    Ok(horizontal.as_ref())
  }

  #[doc = " Returns the topological analysis of the vertical axis."]
  #[must_use]
  pub fn vertical_axis(&self) -> core::result::Result<Option<&Axis>, console_core_never::Never> {
    let [_, vertical] = &self.axes;
    Ok(vertical.as_ref())
  }
}

#[doc = " All constants are defined based on a UPEM of 2048."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.h#L34>"]
#[must_use]
fn derived_constant(
  crate::arguments::DesignConstant {
    units_per_em,
    value,
  }: crate::arguments::DesignConstant,
) -> core::result::Result<i32, console_core_never::Never> {
  Ok(::core::primitive::i32::wrapping_div(
    i32::wrapping_mul(value, units_per_em),
    2048,
  ))
}
