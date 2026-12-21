//! Autohinting state for a font instance.

use super::{
  super::{
    AdjustedMetrics, DrawError, OutlineGlyph, OutlineGlyphCollection, OutlinePen, Target,
    pen::PathStyle,
  },
  ScaleFlags,
  metrics::{Scale, UnscaledStyleMetricsSet, fixed_mul, pix_round},
  outline::Outline,
  shape::{Shaper, ShaperMode},
  style::{GlyphStyle, GlyphStyleMap},
};
use crate::explicit_answers::{LowerBound, Requirements};
use crate::{MetadataProvider, attribute::Style, prelude::Size};
use alloc::sync::Arc;
use console_core_font_reading::{
  FontRef, TableProvider,
  types::{F2Dot14, F26Dot6, GlyphId},
};

#[doc = " We enable \"best effort\" mode by default but allow it to be disabled with"]
#[doc = " a feature for testing."]
#[cfg(feature = "autohint_shaping")]
const SHAPER_MODE: ShaperMode = ShaperMode::BestEffort;
#[cfg(not(feature = "autohint_shaping"))]
const SHAPER_MODE: ShaperMode = ShaperMode::Nominal;

#[doc = " Set of derived glyph styles that are used for automatic hinting."]
#[doc = ""]
#[doc = " These are invariant per font so can be precomputed and reused for multiple"]
#[doc = " instances when requesting automatic hinting with [`Engine::Auto`](super::super::hint::Engine::Auto)."]
#[derive(Clone, Debug)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Cloned hinting instances share one immutable per-font glyph style map"
  )
)]
pub struct GlyphStyles(Arc<GlyphStyleMap>);

impl GlyphStyles {
  #[doc = " Precomputes the full set of glyph styles for the given outlines."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "Build the immutable map once for all hinting sizes using this font"
    )
  )]
  pub fn new(outlines: &OutlineGlyphCollection) -> Result<Self, console_core_never::Never> {
    let Ok(explicit_value) = outlines.font();

    Ok(match explicit_value {
      Some(font) => {
        let glyph_count = match font.maxp().map(|maxp| {
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>({
            let Ok(value) = maxp.num_glyphs();
            value
          });
          migrated_value
        }) {
          Ok(value) => value,
          Err(_missing_maxp_table) => Default::default(),
        };
        let Ok(shaper) = Shaper::new(font, SHAPER_MODE);
        Self(Arc::new({
          let Ok(explicit_value_3) = GlyphStyleMap::new(glyph_count, &shaper);
          explicit_value_3
        }))
      }
      None => Self(Default::default()),
    })
  }

  #[doc = " Returns the style for the given glyph."]
  #[must_use]
  pub fn get(&self, gid: GlyphId) -> Result<Option<GlyphStyle>, console_core_never::Never> {
    let Ok(explicit_value) = self.0.style(gid);

    Ok(explicit_value)
  }
}

#[derive(Clone)]
pub(crate) struct Instance {
  styles: GlyphStyles,
  metrics: UnscaledStyleMetricsSet,
  target: Target,
  is_fixed_width: bool,
  style: Style,
}

impl Instance {
  #[must_use]
  pub fn new(
    font: &FontRef,
    outlines: &OutlineGlyphCollection,
    #[cfg(not(feature = "std"))] coords: &[F2Dot14],
    target: Target,
    styles: Option<GlyphStyles>,
  ) -> Result<Self, console_core_never::Never> {
    let glyph_styles = match styles {
      Some(found_value) => found_value,
      None => {
        let Ok(explicit_value) = GlyphStyles::new(outlines);
        explicit_value
      }
    };
    #[cfg(feature = "std")]
    let Ok(metrics) = UnscaledStyleMetricsSet::lazy(&glyph_styles.0);
    #[cfg(not(feature = "std"))]
    let Ok(metrics) =
      UnscaledStyleMetricsSet::precomputed(font, coords, SHAPER_MODE, &glyph_styles.0);
    let is_fixed_width = match font.post().map(|post| {
      let Ok(is_fixed_pitch) = post.is_fixed_pitch();

      is_fixed_pitch != 0
    }) {
      Ok(value) => value,
      Err(_missing_post_table) => Default::default(),
    };
    let style = font.attributes().style;

    Ok(Self {
      styles: glyph_styles,
      metrics,
      target,
      is_fixed_width,
      style,
    })
  }

  pub fn draw(
    &self,
    size: Size,
    coords: &[F2Dot14],
    glyph: &OutlineGlyph,
    path_style: PathStyle,
    pen: &mut impl OutlinePen,
  ) -> Result<AdjustedMetrics, DrawError> {
    let Ok(font) = glyph.font();
    let Ok(glyph_id) = glyph.glyph_id();
    let Ok(styles_style) = self.styles.0.style(glyph_id);
    let style = styles_style.ok_or(DrawError::GlyphNotFound(glyph_id))?;
    let Ok(metrics_value) = self
      .metrics
      .get(font, coords, SHAPER_MODE, &self.styles.0, glyph_id);
    let metrics = metrics_value.ok_or(DrawError::GlyphNotFound(glyph_id))?;
    let Ok(glyph_units_per_em) = glyph.units_per_em();
    let Ok(units_per_em) = console_core_number_conversion::wrapped::<_, i32>(glyph_units_per_em);
    let Ok(class) = metrics.style_class();
    let Ok(ppem) = size.ppem();
    let pixels = match ppem {
      Some(value) => value,
      None => {
        let Ok(value) =
          console_core_number_conversion::nearest_f32_from_i64(i64::from(units_per_em));
        value
      }
    };
    let Ok(scale) = Scale::new(
      crate::instance::PixelsPerEm(pixels),
      units_per_em,
      self.style,
      self.target,
      class.script.group,
    );
    let mut outline = Outline::default();
    outline.fill(glyph, coords, super::QuirksMode::default())?;
    let Ok(hinted_metrics) =
      super::hint::hint_outline(&mut outline, &metrics, &scale, Some(style));
    let h_advance = outline.advance;
    let Ok(initial) = fixed_mul(h_advance, hinted_metrics.x_scale);
    let Ok(advance_policy) = scale.flags.contains(ScaleFlags::NO_ADVANCE);
    let (is_light, edges) = match self.target {
      console_core_font_hinting::Target::Smooth {
        mode: console_core_font_hinting::SmoothMode::Light,
        ..
      }
      | console_core_font_hinting::Target::Smooth {
        linear_metrics: console_core_font_hinting::LinearMetrics::Preserve,
        ..
      } => (true, None),
      console_core_font_hinting::Target::Mono
      | console_core_font_hinting::Target::Smooth { .. } => (false, hinted_metrics.edge_metrics),
    };
    let (pp1x, pp2x) = match (advance_policy, edges) {
      (crate::explicit_answers::Membership::Excluded, Some(edge_metrics)) => {
        let Ok(advances) = edge_advances(edge_metrics, initial);
        advances
      }
      _ => {
        let Ok(rounded) = pix_round(initial);
        (0, rounded)
      }
    };

    match pp1x {
      0 => {}
      _ => {
        for point in &mut outline.points {
          point.x = i32::wrapping_sub(point.x, pp1x);
        }
      }
    }

    let advance = match Requirements::from(
      !is_light
        && (self.is_fixed_width
          || (metrics.digits_have_same_width
            && matches!(
              {
                let Ok(explicit_value) = style.is_digit();
                explicit_value
              },
              crate::explicit_answers::DigitClass::Digit
            ))),
    ) {
      Requirements::Met => {
        let Ok(explicit_value) = fixed_mul(h_advance, scale.x_scale);
        explicit_value
      }
      Requirements::Unmet => match h_advance {
        0 => 0,
        _ => i32::wrapping_sub(pp2x, pp1x),
      },
    };
    outline.to_path(path_style, pen)?;
    Ok(AdjustedMetrics {
      has_overlaps: {
        let Ok(explicit_value) = glyph.has_overlaps();

        matches!(
          explicit_value,
          Some(crate::explicit_answers::Overlap::Overlapping)
        )
      },
      lsb: None,
      advance_width: Some({
        let Ok(value) = {
          let Ok(pix_round_8) = pix_round(advance);
          let Ok(value) = F26Dot6::from_bits(pix_round_8);
          value
        }
        .to_f32();
        value
      }),
    })
  }
}

fn edge_advances(
  edge_metrics: super::hint::EdgeMetrics,
  mut pp2x: i32,
) -> Result<(i32, i32), console_core_never::Never> {
  let mut pp1x;
  let old_rsb = i32::wrapping_sub(pp2x, edge_metrics.right_opos);
  let old_lsb = edge_metrics.left_opos;
  let new_lsb = edge_metrics.left_pos;
  let mut pp1x_uh = i32::wrapping_sub(new_lsb, old_lsb);
  let mut pp2x_uh = i32::wrapping_add(edge_metrics.right_pos, old_rsb);

  match LowerBound::from(old_lsb < 24) {
    LowerBound::Below => {
      pp1x_uh = i32::wrapping_sub(pp1x_uh, 8);
    }
    LowerBound::NotBelow => {}
  }

  match LowerBound::from(old_rsb < 24) {
    LowerBound::Below => {
      pp2x_uh = i32::wrapping_add(pp2x_uh, 8);
    }
    LowerBound::NotBelow => {}
  }

  let Ok(pix_round_2) = pix_round(pp1x_uh);
  pp1x = pix_round_2;
  let Ok(pix_round_3) = pix_round(pp2x_uh);
  pp2x = pix_round_3;

  match Requirements::from(pp1x >= new_lsb && old_lsb > 0) {
    Requirements::Met => {
      pp1x = i32::wrapping_sub(pp1x, 64);
    }
    Requirements::Unmet => {}
  }

  match Requirements::from(pp2x <= edge_metrics.right_pos && old_rsb > 0) {
    Requirements::Met => {
      pp2x = i32::wrapping_add(pp2x, 64);
    }
    Requirements::Unmet => {}
  }

  Ok((pp1x, pp2x))
}
