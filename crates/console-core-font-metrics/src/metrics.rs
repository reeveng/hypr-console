//! Global font and glyph specific metrics.
//!
//! Metrics are various measurements that define positioning and layout
//! characteristics for a font. They come in two flavors:
//!
//! * Global metrics: these are applicable to all glyphs in a font and generally
//!   define values that are used for the layout of a collection of glyphs. For example,
//!   the ascent, descent and leading values determine the position of the baseline where
//!   a glyph should be rendered as well as the suggested spacing above and below it.
//!
//! * Glyph metrics: these apply to single glyphs. For example, the advance
//!   width value describes the distance between two consecutive glyphs on a line.
//!
//! ### Selecting an "instance"
//! Both global and glyph specific metrics accept two additional pieces of information
//! to select the desired instance of a font:
//! * Size: represented by the [Size] type, this determines the scaling factor that is
//!   applied to all metrics.
//! * Normalized variation coordinates: represented by the [LocationRef] type,
//!   these define the position in design space for a variable font. For a non-variable
//!   font, these coordinates are ignored and you can pass [LocationRef::default()]
//!   as an argument for this parameter.
//!

use console_core_arithmetic::WithinLimitsSubtract;
use console_core_font_reading::{
  FontRef, TableProvider,
  tables::{
    glyf::Glyf, gvar::Gvar, hmtx::LongMetric, hvar::Hvar, loca::Loca, os2::SelectionFlags,
  },
  types::{BigEndian, Fixed, GlyphId},
};
use console_core_never::Never;

use crate::{
  MetadataProvider,
  outline::{DrawSettings, pen::ControlBoundsPen},
};

use super::instance::{LocationRef, NormalizedCoord, Size};

#[doc = " Type for a bounding box with single precision floating point coordinates."]
pub type BoundingBox = console_core_font_reading::types::BoundingBox<f32>;

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "MetricLength stores one fractional distance in the output coordinate system selected by Size"
  )
)]
#[doc = "A length in pixels at the requested size or in font units for unscaled metrics."]
#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub struct MetricLength(pub f32);

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "Degrees is the unit boundary for the signed italic angle from the post table"
  )
)]
#[doc = "A signed angle in degrees."]
#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub struct Degrees(pub f32);

#[doc = " Metrics for a text decoration."]
#[doc = ""]
#[doc = " This represents the suggested offset and thickness of an underline"]
#[doc = " or strikeout text decoration."]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
pub struct Decoration {
  #[doc = " Offset to the top of the decoration from the baseline."]
  pub offset: MetricLength,
  #[doc = " Thickness of the decoration."]
  pub thickness: MetricLength,
}

#[doc = " Metrics that apply to all glyphs in a font."]
#[doc = ""]
#[doc = " These are retrieved for a specific position in the design space."]
#[doc = ""]
#[doc = " This metrics here are derived from the following tables:"]
#[doc = " * [head](https://learn.microsoft.com/en-us/typography/opentype/spec/head): `units_per_em`, `bounds`"]
#[doc = " * [maxp](https://learn.microsoft.com/en-us/typography/opentype/spec/maxp): `glyph_count`"]
#[doc = " * [post](https://learn.microsoft.com/en-us/typography/opentype/spec/post): `is_monospace`, `italic_angle`, `underline`"]
#[doc = " * [OS/2](https://learn.microsoft.com/en-us/typography/opentype/spec/os2): `average_width`, `cap_height`,"]
#[doc = "   `x_height`, `strikeout`, as well as the line metrics: `ascent`, `descent`, `leading` if the `USE_TYPOGRAPHIC_METRICS`"]
#[doc = "   flag is set or the `hhea` line metrics are zero (the Windows metrics are used as a last resort)."]
#[doc = " * [hhea](https://learn.microsoft.com/en-us/typography/opentype/spec/hhea): `max_width`, as well as the line metrics:"]
#[doc = "   `ascent`, `descent`, `leading` if they are non-zero and the `USE_TYPOGRAPHIC_METRICS` flag is not set in the OS/2 table"]
#[doc = ""]
#[doc = " For variable fonts, deltas are computed using the  [MVAR](https://learn.microsoft.com/en-us/typography/opentype/spec/MVAR)"]
#[doc = " table."]
#[derive(Copy, Clone, PartialEq, Default, Debug)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "Fixed pitch is independent of which optional measurements and decorations the font supplies"
  )
)]
pub struct Metrics {
  #[doc = " Number of font design units per em unit."]
  pub units_per_em: u16,
  #[doc = " Number of glyphs in the font."]
  pub glyph_count: u16,
  #[doc = " True if the font is not proportionally spaced."]
  pub is_monospace: bool,
  #[doc = " Italic angle in counter-clockwise degrees from the vertical. Zero for upright text,"]
  #[doc = " negative for text that leans to the right."]
  pub italic_angle: Degrees,
  #[doc = " Distance from the baseline to the top of the alignment box."]
  pub ascent: MetricLength,
  #[doc = " Distance from the baseline to the bottom of the alignment box."]
  pub descent: MetricLength,
  #[doc = " Recommended additional spacing between lines."]
  pub leading: MetricLength,
  #[doc = " Distance from the baseline to the top of a typical English capital."]
  pub cap_height: Option<f32>,
  #[doc = " Distance from the baseline to the top of the lowercase \"x\" or"]
  #[doc = " similar character."]
  pub x_height: Option<f32>,
  #[doc = " Average width of all non-zero width characters in the font."]
  pub average_width: Option<f32>,
  #[doc = " Maximum advance width of all characters in the font."]
  pub max_width: Option<f32>,
  #[doc = " Metrics for an underline decoration."]
  pub underline: Option<Decoration>,
  #[doc = " Metrics for a strikeout decoration."]
  pub strikeout: Option<Decoration>,
  #[doc = " Union of minimum and maximum extents for all glyphs in the font."]
  pub bounds: Option<BoundingBox>,
}

impl Metrics {
  #[doc = " Creates new metrics for the given font, size, and location in"]
  #[doc = " normalized variation space."]
  #[must_use]
  pub fn new<'a>(
    font: &FontRef<'a>,
    size: Size,
    location: impl Into<LocationRef<'a>>,
  ) -> Result<Self, Never> {
    let head = font.head();
    let mut metrics = Metrics {
      units_per_em: (match head.map(|header| {
        let Ok(value) = header.units_per_em();
        value
      }) {
        Ok(value) => value,
        Err(_missing_header) => Default::default(),
      }),
      ..Default::default()
    };
    let Ok(coords) =
      <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
        .effective_coords();
    let Ok(scale) = size.linear_scale(metrics.units_per_em);

    match font.head() {
      Ok(header) => {
        metrics.bounds = Some(BoundingBox {
          x_min: f32::from({
            let Ok(value) = header.x_min();
            value
          }) * scale,
          y_min: f32::from({
            let Ok(value) = header.y_min();
            value
          }) * scale,
          x_max: f32::from({
            let Ok(value) = header.x_max();
            value
          }) * scale,
          y_max: f32::from({
            let Ok(value) = header.y_max();
            value
          }) * scale,
        });
      }
      Err(_missing_head_table) => metrics.bounds = None,
    }

    match font.maxp() {
      Ok(maxp) => {
        metrics.glyph_count = {
          let Ok(value) = maxp.num_glyphs();
          value
        };
      }
      Err(_missing_maxp_table) => metrics.glyph_count = 0,
    }

    match font.post() {
      Ok(post) => {
        let Ok(is_fixed_pitch) = post.is_fixed_pitch();
        metrics.is_monospace = is_fixed_pitch != 0;
        metrics.italic_angle.0 = {
          let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_f64({
            let Ok(italic_angle) = post.italic_angle();
            let Ok(value) = italic_angle.to_f64();
            value
          });
          _converted_number
        };
        metrics.underline = Some(Decoration {
          offset: MetricLength(
            f32::from({
              let Ok(underline_position) = post.underline_position();
              let Ok(value) = underline_position.to_i16();
              value
            }) * scale,
          ),
          thickness: MetricLength(
            f32::from({
              let Ok(underline_thickness) = post.underline_thickness();
              let Ok(value) = underline_thickness.to_i16();
              value
            }) * scale,
          ),
        });
      }
      Err(_missing_post_table) => metrics.underline = None,
    }

    let hhea = font.hhea();

    match &hhea {
      Ok(horizontal) => {
        metrics.max_width = Some(
          f32::from({
            let Ok(hhea_advance_width_max) = horizontal.advance_width_max();
            let Ok(value) = hhea_advance_width_max.to_u16();
            value
          }) * scale,
        );
      }
      Err(_missing_horizontal_header) => {}
    }

    let os2 = match font.os2() {
      Ok(value) => Some(value),
      Err(_missing_os2_table) => None,
    };
    let mut used_typo_metrics = false;

    match &os2 {
      Some(os2_table) => {
        let Ok(fs_selection) = os2_table.fs_selection();
        let Ok(contains) = fs_selection.contains(SelectionFlags::USE_TYPO_METRICS);

        match contains {
          console_core_font_reading::Presence::Present => {
            let Ok(s_typo_ascender) = os2_table.s_typo_ascender();
            metrics.ascent.0 = f32::from(s_typo_ascender) * scale;
            let Ok(s_typo_descender) = os2_table.s_typo_descender();
            metrics.descent.0 = f32::from(s_typo_descender) * scale;
            let Ok(s_typo_line_gap) = os2_table.s_typo_line_gap();
            metrics.leading.0 = f32::from(s_typo_line_gap) * scale;
            used_typo_metrics = true;
          }
          console_core_font_reading::Presence::Absent => {}
        }

        let Ok(x_avg_char_width) = os2_table.x_avg_char_width();
        metrics.average_width = Some(f32::from(x_avg_char_width) * scale);
        let Ok(s_cap_height) = os2_table.s_cap_height();
        metrics.cap_height = s_cap_height.map(|v| f32::from(v) * scale);
        let Ok(sx_height) = os2_table.sx_height();
        metrics.x_height = sx_height.map(|v| f32::from(v) * scale);
        let Ok(y_strikeout_position) = os2_table.y_strikeout_position();
        metrics.strikeout = Some(Decoration {
          offset: MetricLength(f32::from(y_strikeout_position) * scale),
          thickness: MetricLength(
            f32::from({
              let Ok(explicit_value) = os2_table.y_strikeout_size();
              explicit_value
            }) * scale,
          ),
        });
      }
      None => {}
    }

    match crate::explicit_answers::Flag::from(used_typo_metrics) {
      crate::explicit_answers::Flag::Clear => {
        match font.hhea() {
          Ok(horizontal) => {
            metrics.ascent.0 = f32::from({
              let Ok(hhea_ascender) = horizontal.ascender();
              let Ok(value) = hhea_ascender.to_i16();
              value
            }) * scale;
            metrics.descent.0 = f32::from({
              let Ok(hhea_descender) = horizontal.descender();
              let Ok(value) = hhea_descender.to_i16();
              value
            }) * scale;
            metrics.leading.0 = f32::from({
              let Ok(hhea_line_gap) = horizontal.line_gap();
              let Ok(value) = hhea_line_gap.to_i16();
              value
            }) * scale;
          }
          Err(_missing_hhea_table) => {
            metrics.ascent.0 = 0.0;
            metrics.descent.0 = 0.0;
            metrics.leading.0 = 0.0;
          }
        }

        let missing = crate::explicit_answers::Requirements::from(
          ::core::matches!(
            f32::classify(metrics.ascent.0),
            ::core::num::FpCategory::Zero
          ) && ::core::matches!(
            f32::classify(metrics.descent.0),
            ::core::num::FpCategory::Zero
          ),
        );

        match (missing, &os2) {
          (crate::explicit_answers::Requirements::Met, Some(os2_table)) => {
            let Ok(()) = use_fallback_metrics(&mut metrics, os2_table, size);
          }
          _ => {}
        }
      }
      crate::explicit_answers::Flag::Set => {}
    }

    match (font.mvar(), !coords.is_empty()) {
      (Ok(mvar), true) => {
        use console_core_font_reading::tables::mvar::tags::*;
        let metric_delta = |tag| {
          ({
            let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_f64({
              let Ok(value) = match mvar.metric_delta(tag, coords) {
                Ok(value) => value,
                Err(_unavailable_delta) => Default::default(),
              }
              .to_f64();
              value
            });
            _converted_number
          }) * scale
        };
        metrics.ascent.0 += metric_delta(HASC);
        metrics.descent.0 += metric_delta(HDSC);
        metrics.leading.0 += metric_delta(HLGP);

        match &mut metrics.cap_height {
          Some(cap_height) => {
            *cap_height += metric_delta(CPHT);
          }
          None => {}
        }

        match &mut metrics.x_height {
          Some(x_height) => {
            *x_height += metric_delta(XHGT);
          }
          None => {}
        }

        match &mut metrics.underline {
          Some(underline) => {
            underline.offset.0 += metric_delta(UNDO);
            underline.thickness.0 += metric_delta(UNDS);
          }
          None => {}
        }

        match &mut metrics.strikeout {
          Some(strikeout) => {
            strikeout.offset.0 += metric_delta(STRO);
            strikeout.thickness.0 += metric_delta(STRS);
          }
          None => {}
        }
      }
      _ => {}
    }

    Ok(metrics)
  }
}

#[doc = " Glyph specific metrics."]
#[derive(Clone)]
pub struct GlyphMetrics<'a> {
  font: FontRef<'a>,
  size: Size,
  glyph_count: u32,
  fixed_scale: FixedScaleFactor,
  h_metrics: &'a [LongMetric],
  default_advance_width: u16,
  lsbs: &'a [BigEndian<i16>],
  hvar: Option<Hvar<'a>>,
  gvar: Option<Gvar<'a>>,
  loca_glyf: Option<(Loca<'a>, Glyf<'a>)>,
  coords: &'a [NormalizedCoord],
}

enum HorizontalMetric {
  AdvanceWidth,
  LeftSideBearing,
}

impl<'a> GlyphMetrics<'a> {
  #[doc = " Creates new glyph metrics from the given font, size, and location in"]
  #[doc = " normalized variation space."]
  #[must_use]
  pub fn new(
    font: &FontRef<'a>,
    size: Size,
    location: impl Into<LocationRef<'a>>,
  ) -> Result<Self, Never> {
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
    let upem = match font.head().map(|head| {
      let Ok(value) = head.units_per_em();
      value
    }) {
      Ok(value) => value,
      Err(_missing_head_table) => Default::default(),
    };
    let fixed_scale = FixedScaleFactor({
      let Ok(explicit_value) = size.fixed_linear_scale(upem);
      explicit_value
    });
    let Ok(coords) =
      <_ as ::core::convert::Into<crate::instance::LocationRef<'_>>>::into(location)
        .effective_coords();
    let (h_metrics, default_advance_width, lsbs) = match font.hmtx().map(|hmtx| {
      let Ok(h_metrics) = hmtx.h_metrics();
      let default_advance_width = match (h_metrics).last().map(|m| {
        let Ok(value) = m.advance.get();
        value
      }) {
        Some(option_value) => option_value,
        None => 0,
      };
      let Ok(lsbs) = hmtx.left_side_bearings();
      (h_metrics, default_advance_width, lsbs)
    }) {
      Ok(value) => value,
      Err(_missing_hmtx_table) => Default::default(),
    };
    let hvar = match font.hvar() {
      Ok(value) => Some(value),
      Err(_missing_hvar_table) => None,
    };
    let gvar = match font.gvar() {
      Ok(value) => Some(value),
      Err(_missing_gvar_table) => None,
    };
    let loca_glyf = match (font.loca(None), font.glyf()) {
      (Ok(loca), Ok(glyf)) => Some((loca, glyf)),
      _ => None,
    };

    Ok(Self {
      font: font.clone(),
      size,
      glyph_count,
      fixed_scale,
      h_metrics: (h_metrics),
      default_advance_width: (default_advance_width),
      lsbs: (lsbs),
      hvar,
      gvar,
      loca_glyf,
      coords,
    })
  }

  #[doc = " Returns the number of available glyphs in the font."]
  #[must_use]
  pub fn glyph_count(&self) -> Result<u32, Never> {
    Ok(self.glyph_count)
  }

  #[doc = " Returns the advance width for the specified glyph."]
  #[doc = ""]
  #[doc = " If normalized coordinates were provided when constructing glyph metrics and"]
  #[doc = " an `HVAR` table is present, applies the appropriate delta."]
  #[doc = ""]
  #[doc = " Returns `None` if `glyph_id >= self.glyph_count()` or the underlying font"]
  #[doc = " data is invalid."]
  #[must_use]
  pub fn advance_width(&self, glyph_id: GlyphId) -> Result<Option<f32>, Never> {
    self.horizontal_metric(glyph_id, HorizontalMetric::AdvanceWidth)
  }

  #[doc = " Returns the left side bearing for the specified glyph."]
  #[doc = ""]
  #[doc = " If normalized coordinates were provided when constructing glyph metrics and"]
  #[doc = " an `HVAR` table is present, applies the appropriate delta."]
  #[doc = ""]
  #[doc = " Returns `None` if `glyph_id >= self.glyph_count()` or the underlying font"]
  #[doc = " data is invalid."]
  #[must_use]
  pub fn left_side_bearing(&self, glyph_id: GlyphId) -> Result<Option<f32>, Never> {
    self.horizontal_metric(glyph_id, HorizontalMetric::LeftSideBearing)
  }

  fn horizontal_metric(
    &self,
    glyph_id: GlyphId,
    metric: HorizontalMetric,
  ) -> Result<Option<f32>, Never> {
    use crate::explicit_answers::Minimum;
    let Ok(gid) = glyph_id.to_u32();

    match Minimum::from(gid >= self.glyph_count) {
      Minimum::Reached => return Ok(None),
      Minimum::NotReached => {}
    }

    let Ok(index) = console_core_number_conversion::fitted::<_, u64>(gid);
    let base = match (
      &metric,
      self.h_metrics.get({
        let Ok(position) = console_core_number_conversion::index(index);
        position
      }),
    ) {
      (HorizontalMetric::AdvanceWidth, Some(entry)) => {
        let Ok(value) = entry.advance();
        i32::from(value)
      }
      (HorizontalMetric::AdvanceWidth, None) => i32::from(self.default_advance_width),
      (HorizontalMetric::LeftSideBearing, Some(entry)) => {
        let Ok(value) = entry.side_bearing();
        i32::from(value)
      }
      (HorizontalMetric::LeftSideBearing, None) => {
        match self.lsbs.get({
          let Ok(position) = console_core_number_conversion::index(index.within_limits_subtract({
            let Ok(length) = console_core_number_conversion::fixed_index(self.h_metrics.len());
            length
          }));
          position
        }) {
          Some(entry) => {
            let Ok(value) = entry.get();
            i32::from(value)
          }
          None => 0,
        }
      }
    };
    let Ok(delta) = self.horizontal_delta(glyph_id, metric);
    let Ok(scaled) = self.fixed_scale.apply(base.wrapping_add(delta));
    Ok(Some(scaled))
  }

  fn horizontal_delta(&self, glyph_id: GlyphId, metric: HorizontalMetric) -> Result<i32, Never> {
    let hvar = match &self.hvar {
      Some(table) => table,
      None => {
        let Ok(deltas) = self.metric_deltas_from_gvar(glyph_id);
        return Ok(match (metric, deltas) {
          (HorizontalMetric::AdvanceWidth, Some([_, advance])) => advance,
          (HorizontalMetric::LeftSideBearing, Some([bearing, _])) => bearing,
          (_, None) => 0,
        });
      }
    };
    let delta = match metric {
      HorizontalMetric::AdvanceWidth => hvar.advance_width_delta(glyph_id, self.coords),
      HorizontalMetric::LeftSideBearing => hvar.lsb_delta(glyph_id, self.coords),
    };

    match delta {
      Ok(fixed) => {
        let Ok(value) = fixed.to_f64();
        console_core_number_conversion::toward_zero_i32(value)
      }
      Err(_missing_delta) => Ok(0),
    }
  }

  #[doc = " Returns the bounding box for the specified glyph."]
  #[doc = ""]
  #[doc = " Returns `None` if `glyph_id >= self.glyph_count()`, the underlying font"]
  #[doc = " data is invalid."]
  #[must_use]
  pub fn bounds(&self, glyph_id: GlyphId) -> Result<Option<BoundingBox>, Never> {
    match crate::explicit_answers::Alternatives::from(
      self.gvar.is_some()
        || match self.font.cff() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .is_some()
        || match self.font.cff2() {
          Ok(value_) => Some(value_),
          Err(_unreadable_font_data) => None,
        }
        .is_some(),
    ) {
      crate::explicit_answers::Alternatives::Any => {
        return self.bounds_from_outline(glyph_id);
      }
      crate::explicit_answers::Alternatives::None => {}
    }

    let (loca, glyf) = match self.loca_glyf.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(
      match match match loca.get_glyf(glyph_id, glyf) {
        Ok(value_) => Some(value_),
        Err(_unreadable_font_data) => None,
      } {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        Some(glyph) => BoundingBox {
          x_min: ({
            let Ok(explicit_value) = self.fixed_scale.apply({
              let Ok(x_min) = glyph.x_min();
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x_min);
              migrated_value
            });
            explicit_value
          }),
          y_min: ({
            let Ok(explicit_value) = self.fixed_scale.apply({
              let Ok(y_min) = glyph.y_min();
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(y_min);
              migrated_value
            });
            explicit_value
          }),
          x_max: ({
            let Ok(explicit_value) = self.fixed_scale.apply({
              let Ok(x_max) = glyph.x_max();
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(x_max);
              migrated_value
            });
            explicit_value
          }),
          y_max: ({
            let Ok(explicit_value) = self.fixed_scale.apply({
              let Ok(y_max) = glyph.y_max();
              let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(y_max);
              migrated_value
            });
            explicit_value
          }),
        },

        None => BoundingBox::default(),
      },
    ))
  }
}

impl GlyphMetrics<'_> {
  #[must_use]
  fn metric_deltas_from_gvar(&self, glyph_id: GlyphId) -> Result<Option<[i32; 2]>, Never> {
    let (loca, glyf) = match self.loca_glyf.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let checked_value = match self.gvar.as_ref() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let mut deltas =
      match match checked_value.phantom_point_deltas(glyf, loca, self.coords, glyph_id) {
        Ok(value) => Some(value),
        Err(_missing_phantom_deltas) => None,
      }
      .flatten()
      {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      };
    let [first, second, ..] = &mut deltas;
    *second -= *first;

    Ok(Some([*first, *second].map(|delta| {
      let Ok(value) = delta.x.to_i32();
      value
    })))
  }

  #[must_use]
  fn bounds_from_outline(&self, glyph_id: GlyphId) -> Result<Option<BoundingBox>, Never> {
    let Ok(explicit_value) = self.font.outline_glyphs().get(glyph_id);

    Ok(match explicit_value {
      Some(outline) => {
        let Ok(settings) = DrawSettings::unhinted(self.size, self.coords);
        let mut pen = ControlBoundsPen::default();
        (match match outline.draw(settings, &mut pen) {
          Ok(value) => Some(value),
          Err(_unreadable_outline) => None,
        } {
          Some(explicit_value_3) => explicit_value_3,
          None => return Ok(None),
        });
        pen.bounding_box()
      }
      None => None,
    })
  }
}

#[derive(Copy, Clone)]
struct FixedScaleFactor(Fixed);

impl FixedScaleFactor {
  #[inline(always)]
  #[must_use]
  fn apply(self, value: i32) -> Result<f32, Never> {
    let Ok(value_5) = ({
      let Ok(value_4) = self.0.mul_div(
        {
          let Ok(value_2) = Fixed::from_bits(value);
          value_2
        },
        {
          let Ok(value_3) = Fixed::from_bits(64);
          value_3
        },
      );
      value_4
    })
    .to_f32();

    Ok(value_5)
  }
}

fn use_fallback_metrics(
  metrics: &mut Metrics,
  os2_table: &console_core_font_reading::tables::os2::Os2,
  size: Size,
) -> Result<(), Never> {
  let Ok(scale) = size.linear_scale(metrics.units_per_em);
  let Ok(ascent) = os2_table.s_typo_ascender();
  let Ok(descent) = os2_table.s_typo_descender();
  let Ok(gap) = os2_table.s_typo_line_gap();
  let Ok(top) = os2_table.us_win_ascent();
  let Ok(bottom) = os2_table.us_win_descent();

  match (ascent, descent) {
    (0, 0) => {
      metrics.ascent.0 = f32::from(top) * scale;
      metrics.descent.0 = -(f32::from(bottom) * scale);
    }
    (above, below) => {
      metrics.ascent.0 = f32::from(above) * scale;
      metrics.descent.0 = f32::from(below) * scale;
      metrics.leading.0 = f32::from(gap) * scale;
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_font_fixtures::{NOTO_SANS_JP_CFF, SIMPLE_GLYF, VAZIRMATN_VAR};
  use console_core_font_reading::FontRef;

  #[test]
  fn metrics() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(SIMPLE_GLYF)?;
    let metrics = font.metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
    );
    let expected = Metrics {
      units_per_em: 1024,
      glyph_count: 3,
      bounds: Some(BoundingBox {
        x_min: 51.0,
        y_min: -250.0,
        x_max: 998.0,
        y_max: 950.0,
      }),
      average_width: Some(1275.0),
      max_width: None,
      x_height: Some(512.0),
      cap_height: Some(717.0),
      is_monospace: false,
      italic_angle: Degrees(0.0),
      ascent: MetricLength(950.0),
      descent: MetricLength(-250.0),
      leading: MetricLength(0.0),
      underline: None,
      strikeout: Some(Decoration {
        offset: MetricLength(307.0),
        thickness: MetricLength(51.0),
      }),
    };
    assert_eq!(metrics, expected);
    Ok(())
  }

  #[test]
  fn metrics_missing_os2() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(VAZIRMATN_VAR)?;
    let metrics = font.metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
    );
    let expected = Metrics {
      units_per_em: 2048,
      glyph_count: 4,
      bounds: Some(BoundingBox {
        x_min: 29.0,
        y_min: 0.0,
        x_max: 1310.0,
        y_max: 1847.0,
      }),
      average_width: None,
      max_width: Some(1336.0),
      x_height: None,
      cap_height: None,
      is_monospace: false,
      italic_angle: Degrees(0.0),
      ascent: MetricLength(2100.0),
      descent: MetricLength(-1100.0),
      leading: MetricLength(0.0),
      underline: None,
      strikeout: None,
    };
    assert_eq!(metrics, expected);
    Ok(())
  }

  #[test]
  fn glyph_metrics() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(VAZIRMATN_VAR)?;
    let glyph_metrics = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
    );

    let expected = &[
      (908.0, 100.0),
      (1336.0, 29.0),
      (1336.0, 29.0),
      (633.0, 57.0),
    ];
    let mut result = Vec::new();

    for index in 0..4 {
      let Ok(gid) = GlyphId::new(index);
      let Ok(advance) = glyph_metrics.advance_width(gid);
      let Ok(bearing) = glyph_metrics.left_side_bearing(gid);
      let pair = advance
        .zip(bearing)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      result.push(pair);
    }

    assert_eq!(expected, ::core::convert::AsRef::<[_]>::as_ref(&result));
    Ok(())
  }

  #[doc = " Asserts that the results generated with Size::unscaled() and"]
  #[doc = " Size::new(upem) are equal."]
  #[doc = ""]
  #[doc = " See <https://github.com/googlefonts/fontations/issues/590#issuecomment-1711595882>"]
  #[test]
  fn glyph_metrics_unscaled_matches_upem_scale() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(VAZIRMATN_VAR)?;
    let upem = f32::from({
      let head = font.head()?;
      let Ok(value) = head.units_per_em();
      value
    });
    let unscaled_metrics = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
    );
    let upem_metrics = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::new(upem);
        explicit_value
      },
      LocationRef::default(),
    );

    for i in 0..({
      let Ok(explicit_value) = unscaled_metrics.glyph_count();
      explicit_value
    }) {
      let Ok(gid) = GlyphId::new(i);
      assert_eq!(
        ({
          let Ok(explicit_value) = unscaled_metrics.advance_width(gid);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = upem_metrics.advance_width(gid);
          explicit_value
        })
      );
      assert_eq!(
        ({
          let Ok(explicit_value) = unscaled_metrics.left_side_bearing(gid);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = upem_metrics.left_side_bearing(gid);
          explicit_value
        })
      );
    }

    Ok(())
  }

  #[test]
  fn glyph_metrics_var() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(VAZIRMATN_VAR)?;
    let coords = &[({
      let Ok(value) = NormalizedCoord::from_f32(-0.8);
      value
    })];
    let glyph_metrics = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      {
        let Ok(explicit_value) = LocationRef::new(coords);
        explicit_value
      },
    );

    let expected = &[
      (908.0, 100.0),
      (1246.0, 29.0),
      (1246.0, 29.0),
      (556.0, 57.0),
    ];
    let mut result = Vec::new();

    for index in 0..4 {
      let Ok(gid) = GlyphId::new(index);
      let Ok(advance) = glyph_metrics.advance_width(gid);
      let Ok(bearing) = glyph_metrics.left_side_bearing(gid);
      let pair = advance
        .zip(bearing)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      result.push(pair);
    }

    assert_eq!(expected, ::core::convert::AsRef::<[_]>::as_ref(&result));

    let coords_2 = &[({
      let Ok(value) = NormalizedCoord::from_f32(-1.0);
      value
    })];
    let glyph_metrics_2 = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      {
        let Ok(explicit_value) = LocationRef::new(coords_2);
        explicit_value
      },
    );
    let bounds = ({
      let Ok(explicit_value) = glyph_metrics_2.bounds({
        let Ok(value) = GlyphId::new(1);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    assert_eq!(
      bounds,
      BoundingBox {
        x_min: 33.0,
        y_min: 0.0,
        x_max: 1189.0,
        y_max: 1456.0
      }
    );
    Ok(())
  }

  #[test]
  fn glyph_metrics_cff() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(NOTO_SANS_JP_CFF)?;
    let glyph_metrics = font.glyph_metrics(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
    );
    let bounds = ({
      let Ok(explicit_value) = glyph_metrics.bounds({
        let Ok(value) = GlyphId::new(34);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    assert_eq!(
      bounds,
      BoundingBox {
        x_min: 4.0,
        y_min: 0.0,
        x_max: 604.0,
        y_max: 733.0
      }
    );
    Ok(())
  }

  #[test]
  fn glyph_metrics_missing_hvar() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(VAZIRMATN_VAR)?;
    let glyph_count = {
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    };

    for coord in [-1.0, -0.8, 0.0, 0.75, 1.0] {
      let coords = &[({
        let Ok(value) = NormalizedCoord::from_f32(coord);
        value
      })];
      let Ok(location) = LocationRef::new(coords);
      let glyph_metrics = font.glyph_metrics(
        {
          let Ok(explicit_value) = Size::unscaled();
          explicit_value
        },
        location,
      );
      let mut glyph_metrics_no_hvar = glyph_metrics.clone();

      glyph_metrics_no_hvar.hvar = None;

      for gid in 0..glyph_count {
        let gid_2 = GlyphId::from(gid);
        assert_eq!(
          ({
            let Ok(explicit_value) = glyph_metrics.advance_width(gid_2);
            explicit_value
          }),
          ({
            let Ok(explicit_value) = glyph_metrics_no_hvar.advance_width(gid_2);
            explicit_value
          })
        );
        assert_eq!(
          ({
            let Ok(explicit_value) = glyph_metrics.left_side_bearing(gid_2);
            explicit_value
          }),
          ({
            let Ok(explicit_value) = glyph_metrics_no_hvar.left_side_bearing(gid_2);
            explicit_value
          })
        );
      }
    }

    Ok(())
  }

  #[doc = " Ensure our fixed point scaling code matches FreeType for advances."]
  #[doc = ""]
  #[doc = " <https://github.com/googlefonts/fontations/issues/590>"]
  #[test]
  fn match_freetype_glyph_metric_scaling() {
    let font_unit_advances = [639, 561, 524, 258];
    let scaled_advances = [15.335_953, 13.463_959, 12.575_958, 6.191_986];
    let fixed_scale = FixedScaleFactor({
      let Ok(explicit_value) = ({
        let Ok(explicit_value) = Size::new(24.0);
        explicit_value
      })
      .fixed_linear_scale(1000);
      explicit_value
    });

    for (font_unit_advance, expected_scaled_advance) in
      font_unit_advances.iter().zip(scaled_advances)
    {
      let Ok(scaled_advance) = fixed_scale.apply(*font_unit_advance);
      assert_eq!(scaled_advance, expected_scaled_advance);
    }
  }
}
