//! Latin standard stem width computation.

use super::super::{
  QuirksMode, derived_constant,
  metrics::{self, MAX_WIDTHS, UnscaledWidths, WidthMetrics},
  outline::Outline,
  shape::{ShapedCluster, Shaper},
  style::{ScriptGroup, StyleClass},
  topo::{Axis, Dimension, compute_segments, link_segments},
};
use crate::MetadataProvider;
use crate::explicit_answers::Requirements;
use console_core_font_reading::{TableProvider, types::F2Dot14};

#[doc = " Compute all stem widths and initialize standard width and height for the"]
#[doc = " given script."]
#[doc = ""]
#[doc = " Returns width metrics and unscaled widths for each dimension."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L54>"]
#[must_use]
pub(super) fn compute_widths(
  shaper: &Shaper,
  coords: &[F2Dot14],
  style: &StyleClass,
  quirks: QuirksMode,
) -> Result<[(WidthMetrics, UnscaledWidths); 2], console_core_never::Never> {
  let mut result: [(WidthMetrics, UnscaledWidths); 2] = Default::default();
  let Ok(font) = shaper.font();
  let glyphs = font.outline_glyphs();
  let units_per_em = match font.head().map(|head| {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
      let Ok(value) = head.units_per_em();
      value
    });
    migrated_value
  }) {
    Ok(value) => value,
    Err(_missing_head_table) => Default::default(),
  };
  let mut outline = Outline::default();
  let mut axis = Axis::default();
  let Ok(mut cluster_shaper) = shaper.cluster_shaper(style);
  let mut shaped_cluster = ShapedCluster::default();

  let mut glyph = None;

  for cluster in style.script.std_chars.split(' ') {
    let Ok(()) = cluster_shaper.shape(cluster, &mut shaped_cluster);
    let candidate = match shaped_cluster.as_slice() {
      [single] => single.id,
      _ => continue,
    };
    let Ok(id) = candidate.to_u32();

    match id {
      0 => continue,
      _ => {}
    }

    let Ok(found) = glyphs.get(candidate);

    match found {
      Some(outline_glyph) => {
        glyph = Some(outline_glyph);
        break;
      }
      None => {}
    }
  }

  match glyph {
    Some(glyph_2) => {
      let usable = match outline.fill(&glyph_2, coords, quirks) {
        Ok(_) => Requirements::from(!outline.points.is_empty()),
        Err(_unreadable_outline) => Requirements::Unmet,
      };

      match usable {
        Requirements::Met => {
          for (dim, (_metrics, widths)) in [Dimension::Horizontal, Dimension::Vertical]
            .into_iter()
            .zip(result.iter_mut())
          {
            let Ok(()) = measure_axis_widths(&mut outline, &mut axis, dim, widths, units_per_em);
          }
        }
        Requirements::Unmet => {}
      }
    }
    None => {}
  }

  for (metrics, widths) in result.iter_mut() {
    let stdw = match widths.first().copied() {
      Some(found_value) => found_value,
      None => {
        let Ok(explicit_value) = derived_constant(crate::arguments::DesignConstant {
          units_per_em,
          value: 50,
        });
        explicit_value
      }
    };

    metrics.edge_distance_threshold = i32::wrapping_div(stdw, 5);
    metrics.standard_width = stdw;
    metrics.is_extra_light = false;
  }

  Ok(result)
}

fn measure_axis_widths(
  outline: &mut Outline,
  axis: &mut Axis,
  dim: Dimension,
  widths: &mut UnscaledWidths,
  units_per_em: i32,
) -> Result<(), console_core_never::Never> {
  let Ok(()) = axis.reset(dim, outline.orientation);

  matches!(
    {
      let Ok(explicit_value) = compute_segments(outline, axis, ScriptGroup::Default);
      explicit_value
    },
    crate::explicit_answers::SegmentBuild::Complete
  );
  let Ok(()) = link_segments(outline, axis, 0, ScriptGroup::Default, None);
  let segments = axis.segments.as_slice();

  for (segment_ix, segment) in segments.iter().enumerate() {
    let Ok(segment_ix_2) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
    let link_ix = match segment.link_ix {
      Some(link_ix) => link_ix,
      None => continue,
    };

    let Ok(position) = console_core_number_conversion::index(link_ix);
    let link = match segments.get(position) {
      Some(linked) => linked,
      None => continue,
    };

    match (link_ix > segment_ix_2, link.link_ix == Some(segment_ix_2)) {
      (true, true) => {}
      _ => continue,
    }

    let Ok(pos_i32) = console_core_number_conversion::wrapped::<_, i32>(segment.pos);
    let Ok(pos_i32_2) = console_core_number_conversion::wrapped::<_, i32>(link.pos);
    let dist = i32::wrapping_sub(pos_i32, pos_i32_2).abs();

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(widths.len());

    match crate::explicit_answers::LowerBound::from(fixed_index < u64::from(MAX_WIDTHS)) {
      crate::explicit_answers::LowerBound::Below => {
        widths.push(dist);
      }
      crate::explicit_answers::LowerBound::NotBelow => break,
    }
  }

  measure_sort_and_quantize_widths(widths, units_per_em)
}

fn measure_sort_and_quantize_widths(
  widths: &mut UnscaledWidths,
  units_per_em: i32,
) -> Result<(), console_core_never::Never> {
  match crate::explicit_answers::Emptiness::from(widths.is_empty()) {
    crate::explicit_answers::Emptiness::Empty => {
      widths.push(0);
    }
    crate::explicit_answers::Emptiness::NonEmpty => {}
  }

  metrics::sort_and_quantize_widths(widths, i32::wrapping_div(units_per_em, 100))
}

#[cfg(test)]
mod tests {
  use super::{
    super::super::{shape::ShaperMode, style},
    *,
  };
  use console_core_font_reading::FontRef;

  #[test]
  fn computed_widths() -> Result<(), crate::outline::error::DrawError> {
    check_widths(
      console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS,
      super::StyleClass::HEBR,
      [
        (
          WidthMetrics {
            edge_distance_threshold: 10,
            standard_width: 54,
            is_extra_light: false,
          },
          &[54],
        ),
        (
          WidthMetrics {
            edge_distance_threshold: 4,
            standard_width: 21,
            is_extra_light: false,
          },
          &[21, 109],
        ),
      ],
    )?;
    Ok(())
  }

  #[test]
  fn fallback_widths() -> Result<(), crate::outline::error::DrawError> {
    check_widths(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      super::StyleClass::LATN,
      [
        (
          WidthMetrics {
            edge_distance_threshold: 4,
            standard_width: 24,
            is_extra_light: false,
          },
          &[],
        ),
        (
          WidthMetrics {
            edge_distance_threshold: 4,
            standard_width: 24,
            is_extra_light: false,
          },
          &[],
        ),
      ],
    )?;
    Ok(())
  }

  #[test]
  fn cjk_computed_widths() -> Result<(), crate::outline::error::DrawError> {
    check_widths(
      console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS,
      super::StyleClass::HANI,
      [
        (
          WidthMetrics {
            edge_distance_threshold: 13,
            standard_width: 65,
            is_extra_light: false,
          },
          &[65],
        ),
        (
          WidthMetrics {
            edge_distance_threshold: 5,
            standard_width: 29,
            is_extra_light: false,
          },
          &[29],
        ),
      ],
    )?;
    Ok(())
  }

  fn check_widths(
    font_data: &[u8],
    style_class: &'static style::StyleClass,
    expected: [(WidthMetrics, &[i32]); 2],
  ) -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let script = style_class;
    let [(hori_metrics, hori_widths), (vert_metrics, vert_widths)] = {
      let Ok(explicit_value) =
        compute_widths(&shaper, Default::default(), script, QuirksMode::default());
      explicit_value
    };
    assert_eq!(
      hori_metrics,
      match &expected {
        [element, ..] => element,
      }
      .0
    );
    assert_eq!(
      hori_widths.as_slice(),
      match &expected {
        [element, ..] => element,
      }
      .1
    );
    assert_eq!(
      vert_metrics,
      match &expected {
        [_, element, ..] => element,
      }
      .0
    );
    assert_eq!(
      vert_widths.as_slice(),
      match &expected {
        [_, element, ..] => element,
      }
      .1
    );

    Ok(())
  }
}
