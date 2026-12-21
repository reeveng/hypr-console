//! Metrics scaling.
//!
//! Uses the widths and blues computations to generate unscaled metrics for a
//! given style/script.
//!
//! Then applies a scaling factor to those metrics, computes a potentially
//! modified scale, and tags active blue zones.

use super::super::{
  QuirksMode,
  metrics::{
    BlueZones, Scale, ScaledAxisMetrics, ScaledBlue, ScaledStyleMetrics, ScaledWidth,
    UnscaledAxisMetrics, UnscaledBlue, UnscaledStyleMetrics, WidthMetrics, fixed_div, fixed_mul,
    fixed_mul_div, pix_round,
  },
  shape::{Shaper, ShaperMode},
  style::{ScriptGroup, StyleClass},
  topo::Dimension,
};
use crate::explicit_answers::{Alternatives, LowerBound, Membership, Requirements};
use crate::{FontRef, MetadataProvider, instance::NormalizedCoord, prelude::Size};
use console_core_computer_concepts::Equality;
use console_core_font_reading::types::F2Dot14;
use console_core_never::Never;

impl UnscaledStyleMetrics {
  #[doc = " Creates a set of metrics for the given font, normalized coordinates"]
  #[doc = " and style class."]
  #[must_use]
  pub fn new(
    font: &FontRef,
    coords: &[NormalizedCoord],
    style: &StyleClass,
  ) -> Result<Self, Never> {
    let shaper_mode =
      match crate::explicit_answers::Flag::from(cfg!(feature = "autohint_shaping")) {
        crate::explicit_answers::Flag::Set => ShaperMode::BestEffort,
        crate::explicit_answers::Flag::Clear => ShaperMode::Nominal,
      };
    let Ok(shaper) = Shaper::new(font, shaper_mode);

    compute_unscaled_style_metrics(&shaper, coords, style, QuirksMode::Aot)
  }

  #[doc = " Applies the given scale to this set of style metrics."]
  #[must_use]
  pub fn scale(&self, scale: Scale) -> Result<ScaledStyleMetrics, Never> {
    let Ok(explicit_value) = scale_style_metrics(self, scale, QuirksMode::Aot);

    Ok(explicit_value)
  }
}

#[doc = " Computes unscaled metrics for the Latin writing system."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1134>"]
#[must_use]
pub(crate) fn compute_unscaled_style_metrics(
  shaper: &Shaper,
  coords: &[F2Dot14],
  style: &StyleClass,
  quirks: QuirksMode,
) -> Result<UnscaledStyleMetrics, Never> {
  let Ok(charmap) = shaper.charmap();

  let Ok(is_symbol) = charmap.is_symbol();

  match is_symbol {
    crate::explicit_answers::SymbolClass::Symbol => {
      return Ok(UnscaledStyleMetrics {
        class_ix: ({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(style.index);
          migrated_value
        }),
        axes: [
          UnscaledAxisMetrics {
            dim: Dimension::Horizontal,
            ..Default::default()
          },
          UnscaledAxisMetrics {
            dim: Dimension::Vertical,
            ..Default::default()
          },
        ],
        ..Default::default()
      });
    }
    crate::explicit_answers::SymbolClass::Other => {}
  }

  let [hwidths, vwidths] = {
    let Ok(explicit_value) = super::widths::compute_widths(shaper, coords, style, quirks);
    explicit_value
  };
  let [hblues, vblues] = {
    let Ok(explicit_value) = super::blues::compute_unscaled_blues(shaper, coords, style);
    explicit_value
  };
  let glyph_metrics = ({
    let Ok(explicit_value) = shaper.font();
    explicit_value
  })
  .glyph_metrics(
    {
      let Ok(explicit_value) = Size::unscaled();
      explicit_value
    },
    coords,
  );
  let mut digit_advance = None;
  let mut digits_have_same_width = true;

  for ch in '0'..='9' {
    match ({
      let Ok(explicit_value) = charmap.map(ch);
      explicit_value
    })
    .and_then(|gid| {
      let Ok(explicit_value) = glyph_metrics.advance_width(gid);
      explicit_value
    }) {
      Some(advance) => {
        match Requirements::from(digit_advance.is_some() && digit_advance != Some(advance)) {
          Requirements::Met => {
            digits_have_same_width = false;
            break;
          }
          Requirements::Unmet => {}
        }

        digit_advance = Some(advance);
      }
      None => {}
    }
  }

  Ok(UnscaledStyleMetrics {
    class_ix: ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(style.index);
      migrated_value
    }),
    digits_have_same_width,
    axes: [
      UnscaledAxisMetrics {
        dim: Dimension::Horizontal,
        blues: hblues,
        width_metrics: hwidths.0,
        widths: hwidths.1,
      },
      UnscaledAxisMetrics {
        dim: Dimension::Vertical,
        blues: vblues,
        width_metrics: vwidths.0,
        widths: vwidths.1,
      },
    ],
  })
}

#[doc = " Computes scaled metrics for the Latin writing system."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1491>"]
#[must_use]
pub(crate) fn scale_style_metrics(
  unscaled_metrics: &UnscaledStyleMetrics,
  mut scale: Scale,
  quirks: QuirksMode,
) -> Result<ScaledStyleMetrics, Never> {
  let scale_axis_fn = match Equality::from(
    ({
      let Ok(explicit_value) = unscaled_metrics.style_class();
      explicit_value
    })
    .script
    .group
      == ScriptGroup::Default,
  ) {
    Equality::Equal => scale_default_axis_metrics,
    Equality::Unequal => scale_cjk_axis_metrics,
  };
  let scale_axis = |axis: &UnscaledAxisMetrics, scale_2: &mut Scale| {
    let Ok(scaled) = scale_axis_fn(
      axis.dim,
      &axis.widths,
      axis.width_metrics,
      &axis.blues,
      scale_2,
      quirks,
    );
    scaled
  };
  let [horizontal, vertical] = &unscaled_metrics.axes;
  let axes = [
    scale_axis(horizontal, &mut scale),
    scale_axis(vertical, &mut scale),
  ];

  Ok(ScaledStyleMetrics { scale, axes })
}

#[doc = " Computes scaled metrics for a single axis."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1168>"]
fn scale_default_axis_metrics(
  dim: Dimension,
  widths: &[i32],
  width_metrics: WidthMetrics,
  blues: &[UnscaledBlue],
  scale: &mut Scale,
  quirks: QuirksMode,
) -> Result<ScaledAxisMetrics, Never> {
  let mut axis = ScaledAxisMetrics {
    dim,
    ..Default::default()
  };

  match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      axis.scale = scale.x_scale;
      axis.delta = scale.x_delta;
    }
    Equality::Unequal => {
      axis.scale = scale.y_scale;
      axis.delta = scale.y_delta;
    }
  };

  match blues.iter().find(|blue| {
    let Ok(contains) = blue.zones.contains(BlueZones::ADJUSTMENT);

    matches!(contains, Membership::Included)
  }) {
    Some(unscaled_blue) => {
      let Ok(scaled) = fixed_mul(axis.scale, unscaled_blue.overshoot);
      let fitted = i32::wrapping_add(scaled, 40) & !63;

      match Requirements::from(scaled != fitted && dim == Dimension::Vertical) {
        Requirements::Met => {
          let adjustment = crate::arguments::FixedScale {
            value: axis.scale,
            multiplier: fitted,
            divisor: scaled,
          };
          let Ok(()) = adjust_axis_scale(&mut axis, scale, blues, adjustment);
        }
        Requirements::Unmet => {}
      }
    }
    None => {}
  }

  axis.width_metrics = width_metrics;

  match Requirements::from(widths.is_empty() && quirks == QuirksMode::Aot) {
    Requirements::Met => {
      let Ok(scaled) = fixed_mul(axis.scale, axis.width_metrics.standard_width);
      axis.widths.push(ScaledWidth {
        scaled,
        fitted: scaled,
      });
    }
    Requirements::Unmet => {
      for unscaled_width in widths {
        let Ok(scaled) = fixed_mul(axis.scale, *unscaled_width);
        axis.widths.push(ScaledWidth {
          scaled,
          fitted: scaled,
        });
      }
    }
  }

  axis.width_metrics.is_extra_light = ({
    let Ok(explicit_value) = fixed_mul(axis.width_metrics.standard_width, axis.scale);
    explicit_value
  }) < i32::wrapping_add(32, 8);

  match Equality::from(dim == Dimension::Vertical) {
    Equality::Equal => {
      let Ok(()) = scale_vertical_blues(&mut axis, blues);
      let Ok(()) = deactivate_overlapping_blues(&mut axis);
    }
    Equality::Unequal => {}
  }

  Ok(axis)
}

#[doc = " Computes scaled metrics for a single axis for the CJK script group."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.c#L661>"]
fn scale_cjk_axis_metrics(
  dim: Dimension,
  widths: &[i32],
  width_metrics: WidthMetrics,
  blues: &[UnscaledBlue],
  scale: &mut Scale,
  _quirks: QuirksMode,
) -> Result<ScaledAxisMetrics, Never> {
  let mut axis = ScaledAxisMetrics {
    dim,
    ..Default::default()
  };
  axis.dim = dim;

  match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      axis.scale = scale.x_scale;
      axis.delta = scale.x_delta;
    }
    Equality::Unequal => {
      axis.scale = scale.y_scale;
      axis.delta = scale.y_delta;
    }
  };

  let scale_2 = axis.scale;

  for unscaled_blue in blues {
    let position = i32::wrapping_add(
      {
        let Ok(explicit_value) = fixed_mul(unscaled_blue.position, scale_2);
        explicit_value
      },
      axis.delta,
    );
    let overshoot = i32::wrapping_add(
      {
        let Ok(explicit_value) = fixed_mul(unscaled_blue.overshoot, scale_2);
        explicit_value
      },
      axis.delta,
    );
    let mut blue = ScaledBlue {
      position: ScaledWidth {
        scaled: position,
        fitted: position,
      },
      overshoot: ScaledWidth {
        scaled: overshoot,
        fitted: overshoot,
      },
      zones: unscaled_blue.zones,
      is_active: false,
    };

    let Ok(dist) = fixed_mul(
      i32::wrapping_sub(unscaled_blue.position, unscaled_blue.overshoot),
      scale_2,
    );

    match Membership::from((-48..=48).contains(&dist)) {
      Membership::Included => {
        let Ok(pix_round_2) = pix_round(blue.position.scaled);
        blue.position.fitted = pix_round_2;

        let delta1 = i32::wrapping_sub(
          {
            let Ok(explicit_value) = fixed_div(crate::arguments::FixedQuotient {
              numerator: blue.position.fitted,
              denominator: scale_2,
            });
            explicit_value
          },
          unscaled_blue.overshoot,
        );
        let Ok(mut delta2) = fixed_mul(delta1.abs(), scale_2);

        match LowerBound::from(delta2 < 32) {
          LowerBound::Below => {
            delta2 = 0;
          }
          LowerBound::NotBelow => {
            let Ok(pix_round_3) = pix_round(delta2);
            delta2 = pix_round_3;
          }
        }

        match LowerBound::from(delta1 < 0) {
          LowerBound::Below => {
            delta2 = (delta2).wrapping_neg();
          }
          LowerBound::NotBelow => {}
        }

        blue.overshoot.fitted = i32::wrapping_sub(blue.position.fitted, delta2);
        blue.is_active = true;
      }
      Membership::Excluded => {}
    }

    axis.blues.push(blue);
  }

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(widths.len());

  for _ in 0..fixed_index {
    axis.widths.push(ScaledWidth::default());
  }

  axis.width_metrics = width_metrics;

  Ok(axis)
}

fn adjust_axis_scale(
  axis: &mut ScaledAxisMetrics,
  scale: &mut Scale,
  blues: &[UnscaledBlue],
  adjustment: crate::arguments::FixedScale,
) -> Result<(), Never> {
  let Ok(new_scale) = fixed_mul_div(adjustment);

  let mut max_height = scale.units_per_em;

  for blue in blues {
    max_height = max_height
      .max(blue.ascender)
      .max((blue.descender).wrapping_neg());
  }

  let Ok(fixed_mul_2) = fixed_mul(max_height, i32::wrapping_sub(new_scale, axis.scale));
  let mut dist = fixed_mul_2.abs();
  dist &= !127;

  match dist {
    0 => {
      axis.scale = new_scale;
      scale.y_scale = new_scale;
    }
    _ => {}
  }

  Ok(())
}

fn scale_vertical_blues(
  axis: &mut ScaledAxisMetrics,
  blues: &[UnscaledBlue],
) -> Result<(), Never> {
  for unscaled_blue in blues {
    let Ok(fixed_mul_3) = fixed_mul(axis.scale, unscaled_blue.position);
    let scaled_position = i32::wrapping_add(fixed_mul_3, axis.delta);
    let Ok(fixed_mul_4) = fixed_mul(axis.scale, unscaled_blue.overshoot);
    let scaled_overshoot = i32::wrapping_add(fixed_mul_4, axis.delta);
    let mut blue = ScaledBlue {
      position: ScaledWidth {
        scaled: scaled_position,
        fitted: scaled_position,
      },
      overshoot: ScaledWidth {
        scaled: scaled_overshoot,
        fitted: scaled_overshoot,
      },
      zones: unscaled_blue.zones,
      is_active: false,
    };

    let Ok(dist) = fixed_mul(
      i32::wrapping_sub(unscaled_blue.position, unscaled_blue.overshoot),
      axis.scale,
    );

    match Membership::from((-48..=48).contains(&dist)) {
      Membership::Included => {
        let mut delta: i32 = match dist.abs() {
          ..32 => 0,
          32..48 => 32,
          _ => 64,
        };

        match LowerBound::from(dist < 0) {
          LowerBound::Below => {
            delta = (delta).wrapping_neg();
          }
          LowerBound::NotBelow => {}
        }

        let Ok(pix_round_2) = pix_round(blue.position.scaled);
        blue.position.fitted = pix_round_2;
        blue.overshoot.fitted = i32::wrapping_sub(blue.position.fitted, delta);
        blue.is_active = true;
      }
      Membership::Excluded => {}
    }

    axis.blues.push(blue);
  }

  Ok(())
}

fn deactivate_overlapping_blues(axis: &mut ScaledAxisMetrics) -> Result<(), Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.blues.len());

  for blue_ix in 0..fixed_index {
    let Ok(position) = console_core_number_conversion::index(blue_ix);
    let blue = match axis.blues.get(position) {
      Some(item) => *item,
      None => break,
    };

    let Ok(is_sub_top) = blue.zones.is_sub_top();

    match Alternatives::from(
      !matches!(is_sub_top, crate::explicit_answers::SubTopClass::SubTop) || !blue.is_active,
    ) {
      Alternatives::Any => continue,
      Alternatives::None => {}
    }

    'over_blue2_2: for blue2 in &axis.blues {
      let Ok(blue2_is_sub_top) = blue2.zones.is_sub_top();

      match Alternatives::from(
        matches!(
          blue2_is_sub_top,
          crate::explicit_answers::SubTopClass::SubTop
        ) || !blue2.is_active,
      ) {
        Alternatives::Any => continue 'over_blue2_2,
        Alternatives::None => {}
      }

      match Requirements::from(
        blue2.position.fitted <= blue.overshoot.fitted
          && blue2.overshoot.fitted >= blue.position.fitted,
      ) {
        Requirements::Met => {
          match axis.blues.get_mut(position) {
            Some(item) => item.is_active = false,
            None => break 'over_blue2_2,
          }

          break 'over_blue2_2;
        }
        Requirements::Unmet => {}
      }
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{
    super::super::{shape::ShaperMode, style},
    *,
  };
  use crate::attribute::Style;
  use console_core_font_reading::{FontRef, TableProvider};

  #[test]
  fn scaled_metrics_default() -> Result<(), crate::outline::error::DrawError> {
    let scaled_metrics = make_scaled_metrics(
      console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS,
      StyleClass::HEBR,
    )?;

    assert_eq!(scaled_metrics.scale.x_scale, 67109);
    assert_eq!(scaled_metrics.scale.y_scale, 67109);
    assert_eq!(scaled_metrics.scale.x_delta, 0);
    assert_eq!(scaled_metrics.scale.y_delta, 0);

    let h_axis = {
      let [_explicit_part, ..] = &scaled_metrics.axes;
      _explicit_part
    };
    let expected_h_widths = [55];

    let Ok(()) = check_axis(h_axis, &expected_h_widths, &[]);

    assert!(!h_axis.width_metrics.is_extra_light);

    let v_axis = {
      let [_, _explicit_part, ..] = &scaled_metrics.axes;
      _explicit_part
    };
    let expected_v_widths = [22, 112];

    #[rustfmt::skip]
        let expected_v_blues = [

            ScaledBlue::from(((606, 576), (606, 576), BlueZones::TOP, true)),
            ScaledBlue::from(((0, 0), (-9, 0), BlueZones::default(), true)),
            ScaledBlue::from(((-246, -256), (-246, -256), BlueZones::default(), true)),
        ];
    let Ok(()) = check_axis(v_axis, &expected_v_widths, &expected_v_blues);

    assert!(v_axis.width_metrics.is_extra_light);
    Ok(())
  }

  #[test]
  fn cjk_scaled_metrics() -> Result<(), crate::outline::error::DrawError> {
    let scaled_metrics = make_scaled_metrics(
      console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS,
      StyleClass::HANI,
    )?;

    assert_eq!(scaled_metrics.scale.x_scale, 67109);
    assert_eq!(scaled_metrics.scale.y_scale, 67109);
    assert_eq!(scaled_metrics.scale.x_delta, 0);
    assert_eq!(scaled_metrics.scale.y_delta, 0);

    let h_axis = {
      let [_explicit_part, ..] = &scaled_metrics.axes;
      _explicit_part
    };
    let expected_h_widths = [0];
    let Ok(()) = check_axis(h_axis, &expected_h_widths, &[]);

    assert!(!h_axis.width_metrics.is_extra_light);

    let v_axis = {
      let [_, _explicit_part, ..] = &scaled_metrics.axes;
      _explicit_part
    };
    let expected_v_widths = [0];

    #[rustfmt::skip]
        let expected_v_blues = [

            ScaledBlue::from(((857, 832), (844, 832), BlueZones::TOP, true)),
            ScaledBlue::from(((-80, -64), (-68, -64), BlueZones::default(), true)),
        ];

    let Ok(()) = check_axis(v_axis, &expected_v_widths, &expected_v_blues);

    assert!(!v_axis.width_metrics.is_extra_light);
    Ok(())
  }

  fn make_scaled_metrics(
    font_data: &[u8],
    style_class: &'static style::StyleClass,
  ) -> Result<ScaledStyleMetrics, crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let class = style_class;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let Ok(unscaled_metrics) =
      compute_unscaled_style_metrics(&shaper, Default::default(), class, QuirksMode::default());
    let Ok(scale) = Scale::new(
      crate::instance::PixelsPerEm(16.0),
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
          let head = font.head()?;
          let Ok(value) = head.units_per_em();
          value
        });
        migrated_value
      },
      Style::Normal,
      Default::default(),
      class.script.group,
    );

    let Ok(metrics) = scale_style_metrics(&unscaled_metrics, scale, QuirksMode::default());
    Ok(metrics)
  }

  fn check_axis(
    axis: &ScaledAxisMetrics,
    expected_widths: &[i32],
    expected_blues: &[ScaledBlue],
  ) -> Result<(), Never> {
    let widths = axis
      .widths
      .iter()
      .map(|width| width.scaled)
      .collect::<Vec<_>>();
    assert_eq!(widths, expected_widths);
    assert_eq!(axis.blues.as_slice(), expected_blues);

    Ok(())
  }

  impl From<(i32, i32)> for ScaledWidth {
    fn from(value: (i32, i32)) -> Self {
      Self {
        scaled: value.0,
        fitted: value.1,
      }
    }
  }

  impl From<((i32, i32), (i32, i32), BlueZones, bool)> for ScaledBlue {
    fn from(value: ((i32, i32), (i32, i32), BlueZones, bool)) -> Self {
      Self {
        position: <crate::outline::autohint::metrics::ScaledWidth as ::core::convert::From<(
          i32,
          i32,
        )>>::from(value.0),
        overshoot: <crate::outline::autohint::metrics::ScaledWidth as ::core::convert::From<(
          i32,
          i32,
        )>>::from(value.1),
        zones: value.2,
        is_active: value.3,
      }
    }
  }
}
