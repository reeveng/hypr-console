//! Autohinting specific metrics.

use console_core_computer_concepts::Equality;
use console_core_font_hinting::{LinearMetrics, SmoothMode};
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use alloc::vec;
mod blues;
mod scale;
mod widths;

use super::{
  super::Target,
  QuirksMode,
  shape::{Shaper, ShaperMode},
  style::{GlyphStyleMap, ScriptGroup, StyleClass},
  topo::Dimension,
};
use crate::{FontRef, attribute::Style};
use alloc::vec::Vec;
use console_core_font_reading::types::{F2Dot14, Fixed, GlyphId};
#[cfg(feature = "std")]
use std::sync::{Arc, RwLock};

pub use blues::{BlueZones, ScaledBlue, UnscaledBlue};
pub(crate) use blues::{ScaledBlues, UnscaledBlues};
pub(crate) use scale::{compute_unscaled_style_metrics, scale_style_metrics};

#[doc = " Maximum number of widths, same for Latin and CJK."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.h#L65>"]
#[doc = " and <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.h#L55>"]
pub(crate) const MAX_WIDTHS: u8 = 16;

#[doc = " Unscaled metrics for a single axis."]
#[doc = ""]
#[doc = " This is the union of the Latin and CJK axis records."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.h#L88>"]
#[doc = " and <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.h#L73>"]
#[derive(Clone, Default, Debug)]
pub struct UnscaledAxisMetrics {
  #[doc = " The dimension of this axis."]
  pub dim: Dimension,
  pub(crate) widths: UnscaledWidths,
  #[doc = " The unscaled width metrics for the axis."]
  pub width_metrics: WidthMetrics,
  pub(crate) blues: UnscaledBlues,
}

impl UnscaledAxisMetrics {
  #[doc = " Returns the set of unscaled widths."]
  #[must_use]
  pub fn widths(&self) -> Result<&[i32], Never> {
    Ok(self.widths.as_slice())
  }

  #[doc = " Returns the set of unscaled blues."]
  #[must_use]
  pub fn blues(&self) -> Result<&[UnscaledBlue], Never> {
    Ok(self.blues.as_slice())
  }

  #[doc = " Returns the largest width, if any."]
  #[must_use]
  pub fn max_width(&self) -> Result<Option<i32>, Never> {
    Ok(self.widths.last().copied())
  }
}

#[doc = " Scaled metrics for a single axis."]
#[derive(Clone, Default, Debug)]
pub struct ScaledAxisMetrics {
  #[doc = " The dimension of this axis."]
  pub dim: Dimension,
  #[doc = " Font unit to 26.6 scale in the axis direction."]
  pub scale: i32,
  #[doc = " 1/64 pixel delta in the axis direction."]
  pub delta: i32,
  pub(crate) widths: ScaledWidths,
  #[doc = " The scaled width metrics."]
  pub width_metrics: WidthMetrics,
  pub(crate) blues: ScaledBlues,
}

impl ScaledAxisMetrics {
  #[doc = " Returns the set of scaled widths."]
  #[must_use]
  pub fn widths(&self) -> Result<&[ScaledWidth], Never> {
    Ok(self.widths.as_slice())
  }

  #[doc = " Returns the set of scaled blues."]
  #[must_use]
  pub fn blues(&self) -> Result<&[ScaledBlue], Never> {
    Ok(self.blues.as_slice())
  }
}

#[doc = " Unscaled metrics for a single style and script."]
#[derive(Clone, Default, Debug)]
pub struct UnscaledStyleMetrics {
  #[doc = " Index of style class."]
  pub(crate) class_ix: u16,
  #[doc = " Monospaced digits?"]
  pub digits_have_same_width: bool,
  #[doc = " Per-dimension unscaled metrics."]
  pub(crate) axes: [UnscaledAxisMetrics; 2],
}

impl UnscaledStyleMetrics {
  #[doc = " Returns the associated style class."]
  #[must_use]
  pub fn style_class(&self) -> Result<&'static StyleClass, Never> {
    let Ok(class) = StyleClass::from_index(self.class_ix);
    Ok(match class {
      Some(style) => style,
      None => StyleClass::NONE,
    })
  }

  #[doc = " Returns unscaled metrics for the horizontal axis."]
  #[must_use]
  pub fn horizontal_metrics(&self) -> Result<&UnscaledAxisMetrics, Never> {
    let [_explicit_part, ..] = &self.axes;

    Ok(_explicit_part)
  }

  #[doc = " Returns unscaled metrics for the vertical axis."]
  #[must_use]
  pub fn vertical_metrics(&self) -> Result<&UnscaledAxisMetrics, Never> {
    let [_, _explicit_part, ..] = &self.axes;

    Ok(_explicit_part)
  }
}

#[doc = " The set of unscaled style metrics for a single font."]
#[doc = ""]
#[doc = " For a variable font, this is dependent on the location in variation space."]
#[derive(Clone, Debug)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Clones for one variation location share lazily computed metrics behind the same lock"
  )
)]
pub(crate) enum UnscaledStyleMetricsSet {
  #[cfg(any(test, not(feature = "std")))]
  Precomputed(Vec<UnscaledStyleMetrics>),
  #[cfg(feature = "std")]
  Lazy(Arc<RwLock<Vec<Option<UnscaledStyleMetrics>>>>),
}

impl UnscaledStyleMetricsSet {
  #[doc = " Creates a precomputed style metrics set containing all metrics"]
  #[doc = " required by the glyph map."]
  #[must_use]
  #[cfg(any(test, not(feature = "std")))]
  pub fn precomputed(
    font: &FontRef,
    coords: &[F2Dot14],
    shaper_mode: ShaperMode,
    style_map: &GlyphStyleMap,
  ) -> Result<Self, Never> {
    let Ok(shaper) = Shaper::new(font, shaper_mode);
    let mut vec = Vec::new();
    vec.extend(
      ({
        let Ok(explicit_value) = style_map.metrics_styles();
        explicit_value
      })
      .map(|style| {
        let Ok(explicit_value) =
          compute_unscaled_style_metrics(&shaper, coords, style, QuirksMode::default());
        explicit_value
      }),
    );

    Ok(Self::Precomputed(vec))
  }

  #[doc = " Creates an unscaled style metrics set where each entry will be"]
  #[doc = " initialized as needed."]
  #[cfg(feature = "std")]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "The locked cache is shared by cloned instances to compute each unscaled style once"
    )
  )]
  pub fn lazy(style_map: &GlyphStyleMap) -> Result<Self, Never> {
    let Ok(count) = style_map.metrics_count();
    let Ok(size) = console_core_number_conversion::index(count);
    let vec = vec![None; size.min(super::style::STYLE_CLASSES.len())];

    Ok(Self::Lazy(Arc::new(RwLock::new(vec))))
  }

  #[doc = " Returns the unscaled style metrics for the given style map and glyph"]
  #[doc = " identifier."]
  #[must_use]
  pub fn get(
    &self,
    font: &FontRef,
    coords: &[F2Dot14],
    shaper_mode: ShaperMode,
    style_map: &GlyphStyleMap,
    glyph_id: GlyphId,
  ) -> Result<Option<UnscaledStyleMetrics>, Never> {
    let style = {
      let Ok(explicit_value) = style_map.style(glyph_id);

      match explicit_value {
        Some(parsed) => parsed,
        None => return Ok(None),
      }
    };
    let index = {
      let Ok(explicit_value) = style_map.metrics_index(style);

      match explicit_value {
        Some(parsed) => parsed,
        None => return Ok(None),
      }
    };

    Ok(match self {
      #[cfg(any(test, not(feature = "std")))]
      Self::Precomputed(metrics) => (metrics.get({
        let Ok(position) = console_core_number_conversion::index(index);
        position
      }))
      .cloned(),
      #[cfg(feature = "std")]
      Self::Lazy(lazy) => {
        let read = match lazy.read() {
          Ok(entries) => entries,
          Err(_poisoned_cache) => return Ok(None),
        };
        let entry = match read.font_record(index) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        };

        match &entry {
          Some(metrics) => {
            return Ok(Some(metrics.clone()));
          }
          None => {}
        }

        core::mem::drop(read);

        let Ok(shaper) = Shaper::new(font, shaper_mode);
        let style_class = {
          let Ok(explicit_value) = style.style_class();

          match explicit_value {
            Some(parsed) => parsed,
            None => return Ok(None),
          }
        };
        let Ok(metrics) =
          compute_unscaled_style_metrics(&shaper, coords, style_class, QuirksMode::default());
        let mut write_guard = match lazy.write() {
          Ok(entries) => entries,
          Err(_poisoned_cache) => return Ok(Some(metrics)),
        };
        *(match write_guard.font_record_mut(index) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        }) = Some(metrics.clone());
        Some(metrics)
      }
    })
  }
}

#[doc = " Scaled metrics for a single style and script."]
#[derive(Clone, Default, Debug)]
pub struct ScaledStyleMetrics {
  #[doc = " Multidimensional scaling factors and deltas."]
  pub scale: Scale,
  #[doc = " Per-dimension scaled metrics."]
  pub(crate) axes: [ScaledAxisMetrics; 2],
}

impl ScaledStyleMetrics {
  #[doc = " Returns unscaled metrics for the horizontal axis."]
  #[must_use]
  pub fn horizontal_metrics(&self) -> Result<&ScaledAxisMetrics, Never> {
    let [_explicit_part, ..] = &self.axes;

    Ok(_explicit_part)
  }

  #[doc = " Returns unscaled metrics for the vertical axis."]
  #[must_use]
  pub fn vertical_metrics(&self) -> Result<&ScaledAxisMetrics, Never> {
    let [_, _explicit_part, ..] = &self.axes;

    Ok(_explicit_part)
  }
}

#[doc = " Metrics for the set of stems along a single axis."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct WidthMetrics {
  #[doc = " Used for creating edges."]
  pub edge_distance_threshold: i32,
  #[doc = " Default stem thickness."]
  pub standard_width: i32,
  #[doc = " Is standard width very light?"]
  pub is_extra_light: bool,
}

pub(crate) type UnscaledWidths = Vec<i32>;

#[doc = " A scaled stem width."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct ScaledWidth {
  #[doc = " Width after applying scale."]
  pub scaled: i32,
  #[doc = " Grid-fitted width."]
  pub fitted: i32,
}

pub(crate) type ScaledWidths = Vec<ScaledWidth>;

#[doc = " Flags that define how scaling and hinting is applied."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct ScaleFlags(pub(crate) u32);

impl ScaleFlags {
  #[doc = " Stem width snapping."]
  pub const HORIZONTAL_SNAP: Self = Self(1 << 0);
  #[doc = " Stem height snapping."]
  pub const VERTICAL_SNAP: Self = Self(1 << 1);
  #[doc = " Stem width/height adjustment."]
  pub const STEM_ADJUST: Self = Self(1 << 2);
  #[doc = " Monochrome rendering."]
  pub const MONO: Self = Self(1 << 3);
  #[doc = " Disable horizontal hinting."]
  pub const NO_HORIZONTAL: Self = Self(1 << 4);
  #[doc = " Disable vertical hinting."]
  pub const NO_VERTICAL: Self = Self(1 << 5);
  #[doc = " Disable advance hinting."]
  pub const NO_ADVANCE: Self = Self(1 << 6);
}

impl ScaleFlags {
  #[doc = " Creates new flags, truncating the given bits to valid values."]
  #[must_use]
  pub const fn from_bits_truncate(bits: u32) -> Result<Self, Never> {
    Ok(Self(bits & 0b1111111))
  }

  #[doc = " Returns the underlying flag bits."]
  #[must_use]
  pub const fn to_bits(self) -> Result<u32, Never> {
    Ok(self.0)
  }

  #[doc = " Returns true if `self` contains all flags in `other`."]
  #[must_use]
  pub const fn contains(self, other: Self) -> Result<crate::explicit_answers::Membership, Never> {
    use console_core_computer_concepts::BitMask;

    BitMask(self.0).contains(BitMask(other.0))
  }

  #[doc = " Returns true if `self` contains any flags in `other`."]
  #[must_use]
  pub const fn intersects(self, other: Self) -> Result<crate::explicit_answers::Overlap, Never> {
    Ok(match self.0 & other.0 {
      0 => crate::explicit_answers::Overlap::Disjoint,
      _ => crate::explicit_answers::Overlap::Overlapping,
    })
  }
}

impl core::ops::Not for ScaleFlags {
  type Output = Self;

  fn not(self) -> Self::Output {
    Self(!self.0)
  }
}

impl core::ops::BitOr for ScaleFlags {
  type Output = Self;

  fn bitor(self, rhs: Self) -> Self::Output {
    Self(self.0 | rhs.0)
  }
}

impl core::ops::BitOrAssign for ScaleFlags {
  fn bitor_assign(&mut self, rhs: Self) {
    self.0 |= rhs.0;
  }
}

impl core::ops::BitAnd for ScaleFlags {
  type Output = Self;

  fn bitand(self, rhs: Self) -> Self::Output {
    Self(self.0 & rhs.0)
  }
}

impl core::ops::BitAndAssign for ScaleFlags {
  fn bitand_assign(&mut self, rhs: Self) {
    self.0 &= rhs.0;
  }
}

#[doc = " Captures scaling parameters which may be modified during metrics"]
#[doc = " computation."]
#[derive(Copy, Clone, Default, Debug)]
pub struct Scale {
  #[doc = " Flags that determine hinting functionality."]
  pub flags: ScaleFlags,
  #[doc = " Font unit to 26.6 scale in the X direction."]
  pub x_scale: i32,
  #[doc = " Font unit to 26.6 scale in the Y direction."]
  pub y_scale: i32,
  #[doc = " In 1/64 device pixels."]
  pub x_delta: i32,
  #[doc = " In 1/64 device pixels."]
  pub y_delta: i32,
  #[doc = " Font size in pixels per em."]
  pub size: crate::instance::PixelsPerEm,
  #[doc = " From the source font."]
  pub units_per_em: i32,
}

impl Scale {
  #[doc = " Create initial scaling parameters from metrics and hinting target."]
  #[must_use]
  pub fn new(
    size: crate::instance::PixelsPerEm,
    units_per_em: i32,
    font_style: Style,
    target: Target,
    group: ScriptGroup,
  ) -> Result<Self, Never> {
    let Ok(fixed_value) = Fixed::from_bits(units_per_em);
    let scale = ({
      let Ok(toward_zero_i32_2) =
        console_core_number_conversion::toward_zero_i32(f64::from(size.0 * 64.0));
      let Ok(value) = Fixed::from_bits(toward_zero_i32_2);
      value
    } / fixed_value)
      .to_bits();
    let Ok(mut flags) = Self::prepare_flags(target);

    match target {
      Target::Mono
      | Target::Smooth {
        mode: SmoothMode::Normal | SmoothMode::VerticalLcd,
        linear_metrics: LinearMetrics::Hint,
        ..
      } => flags |= ScaleFlags::STEM_ADJUST,
      Target::Smooth { .. } => {}
    }

    let Ok(adjust) = flags.contains(ScaleFlags::STEM_ADJUST);

    match (group, adjust, font_style) {
      (ScriptGroup::Default, crate::explicit_answers::Membership::Included, Style::Normal) => {}
      (ScriptGroup::Default, ..) => flags |= ScaleFlags::NO_HORIZONTAL,
      (ScriptGroup::Cjk | ScriptGroup::Indic, ..) => flags |= ScaleFlags::NO_ADVANCE,
    }

    let Ok(scale_2) = scale;
    Ok(Self {
      x_scale: scale_2,
      y_scale: ({
        let Ok(value) = scale;
        value
      }),
      x_delta: 0,
      y_delta: 0,
      size,
      units_per_em,
      flags,
    })
  }

  fn prepare_flags(target: Target) -> Result<ScaleFlags, Never> {
    let mut flags = ScaleFlags::default();

    match target {
      Target::Mono => {
        flags |= ScaleFlags::MONO | ScaleFlags::HORIZONTAL_SNAP | ScaleFlags::VERTICAL_SNAP;
      }
      Target::Smooth {
        mode: SmoothMode::Lcd,
        ..
      } => flags |= ScaleFlags::HORIZONTAL_SNAP,
      Target::Smooth {
        mode: SmoothMode::VerticalLcd,
        ..
      } => flags |= ScaleFlags::VERTICAL_SNAP,
      Target::Smooth {
        mode: SmoothMode::Normal | SmoothMode::Light,
        ..
      } => {}
    }

    Ok(flags)
  }
}

pub(crate) fn sort_and_quantize_widths(
  widths: &mut UnscaledWidths,
  threshold: i32,
) -> Result<(), Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(widths.len());

  match crate::explicit_answers::Maximum::from(fixed_index <= 1) {
    crate::explicit_answers::Maximum::Within => return Ok(()),
    crate::explicit_answers::Maximum::Outside => {}
  }

  widths.sort_unstable();
  let table = widths.as_mut_slice();
  let mut cur_ix = 0;
  let mut cur_val = *match table.font_record(cur_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let last_ix = {
    let Ok(length) = console_core_number_conversion::fixed_index(table.len());
    length
  }
  .wrapping_sub(1);

  for mut ix in 1..=last_ix {
    let value = match table.font_record(ix) {
      Ok(element) => *element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match (value.wrapping_sub(cur_val) <= threshold, ix == last_ix) {
      (true, false) => continue,
      (true, true) => ix = ix.wrapping_add(1),
      (false, _) => {}
    }

    let mut sum = 0;

    let Ok(indices) = console_core_number_conversion::indices(cur_ix..ix);

    for val in match table.get_mut(indices) {
      Some(element) => element,
      None => return Ok(()),
    } {
      {
        let amount = *val;
        sum = i32::wrapping_add(sum, amount);
      };

      *val = 0;
    }

    *match table.font_record_mut(cur_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    } = match i32::try_from(ix)
      .map_or_else(|_outside_integer_range| None, Some)
      .and_then(|count| sum.checked_div(count))
    {
      Some(mean) => mean,
      None => return Ok(()),
    };

    match crate::explicit_answers::LowerBound::from(ix < last_ix) {
      crate::explicit_answers::LowerBound::NotBelow => continue,
      crate::explicit_answers::LowerBound::Below => {}
    }

    cur_ix = u64::wrapping_add(ix, 1);
    cur_val = *match table.font_record(cur_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
  }

  cur_ix = 1;

  let Ok(ix_2_limit) = console_core_number_conversion::fixed_index(table.len());

  for ix_2 in 1..ix_2_limit {
    match Equality::from(
      *match table.font_record(ix_2) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      } == 0,
    ) {
      Equality::Unequal => {
        *match table.font_record_mut(cur_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        } = *match table.font_record(ix_2) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };
        cur_ix = u64::wrapping_add(cur_ix, 1);
      }
      Equality::Equal => {}
    }
  }

  widths.truncate({
    let Ok(position) = console_core_number_conversion::index(cur_ix);
    position
  });

  Ok(())
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit024_no_swappable_params",
  expect(
    explicit024_no_swappable_params,
    reason = "both operands are 16.16 fixed-point factors and exchanging them gives the identical product"
  )
)]
pub(crate) fn fixed_mul(a: i32, b: i32) -> Result<i32, Never> {
  let Ok(value) = ({
    let Ok(value) = Fixed::from_bits(a);
    value
  } * {
    let Ok(value) = Fixed::from_bits(b);
    value
  })
  .to_bits();

  Ok(value)
}

#[must_use]
pub(crate) fn fixed_div(
  crate::arguments::FixedQuotient {
    numerator: a,
    denominator: b,
  }: crate::arguments::FixedQuotient,
) -> Result<i32, Never> {
  let Ok(value) = ({
    let Ok(value) = Fixed::from_bits(a);
    value
  } / {
    let Ok(value) = Fixed::from_bits(b);
    value
  })
  .to_bits();

  Ok(value)
}

#[must_use]
pub(crate) fn fixed_mul_div(
  crate::arguments::FixedScale {
    value: a,
    multiplier: b,
    divisor: c,
  }: crate::arguments::FixedScale,
) -> Result<i32, Never> {
  let Ok(value) = ({
    let Ok(value) = ({
      let Ok(value) = Fixed::from_bits(a);
      value
    })
    .mul_div(
      {
        let Ok(value) = Fixed::from_bits(b);
        value
      },
      {
        let Ok(value) = Fixed::from_bits(c);
        value
      },
    );
    value
  })
  .to_bits();

  Ok(value)
}

#[must_use]
pub(crate) fn pix_round(a: i32) -> Result<i32, Never> {
  pix_floor(a.wrapping_add(32))
}

#[must_use]
pub(crate) fn pix_floor(a: i32) -> Result<i32, Never> {
  Ok(a & !63)
}

#[cfg(test)]
mod tests {
  use super::{
    super::{
      shape::{Shaper, ShaperMode},
      style::STYLE_CLASSES,
    },
    *,
  };
  use console_core_font_reading::TableProvider;

  #[test]
  fn target_and_script_select_independent_snap_and_advance_flags() {
    use crate::instance::PixelsPerEm;
    use console_core_font_hinting::SymmetricRendering;
    let mono = ScaleFlags::MONO
      | ScaleFlags::HORIZONTAL_SNAP
      | ScaleFlags::VERTICAL_SNAP
      | ScaleFlags::STEM_ADJUST;
    let lcd = Target::from(SmoothMode::Lcd);
    let vertical = Target::from(SmoothMode::VerticalLcd);
    let preserve = Target::Smooth {
      mode: SmoothMode::VerticalLcd,
      symmetric_rendering: SymmetricRendering::Enabled,
      linear_metrics: LinearMetrics::Preserve,
    };

    for (target, style, group, expected) in [
      (Target::Mono, Style::Normal, ScriptGroup::Default, mono),
      (
        Target::Mono,
        Style::Italic,
        ScriptGroup::Default,
        mono | ScaleFlags::NO_HORIZONTAL,
      ),
      (
        Target::from(SmoothMode::Light),
        Style::Normal,
        ScriptGroup::Default,
        ScaleFlags::NO_HORIZONTAL,
      ),
      (
        lcd,
        Style::Normal,
        ScriptGroup::Default,
        ScaleFlags::HORIZONTAL_SNAP | ScaleFlags::NO_HORIZONTAL,
      ),
      (
        vertical,
        Style::Normal,
        ScriptGroup::Default,
        ScaleFlags::VERTICAL_SNAP | ScaleFlags::STEM_ADJUST,
      ),
      (
        preserve,
        Style::Normal,
        ScriptGroup::Default,
        ScaleFlags::VERTICAL_SNAP | ScaleFlags::NO_HORIZONTAL,
      ),
      (
        preserve,
        Style::Italic,
        ScriptGroup::Cjk,
        ScaleFlags::VERTICAL_SNAP | ScaleFlags::NO_ADVANCE,
      ),
    ] {
      let Ok(scale) = Scale::new(PixelsPerEm(16.0), 1000, style, target, group);
      assert_eq!(scale.flags, expected, "{target:?} {style:?} {group:?}");
    }
  }

  #[test]
  fn sort_widths() {
    assert_eq!(
      ({
        let Ok(explicit_value) = sort_widths_helper(&[1], 10);
        explicit_value
      }),
      &[1]
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = sort_widths_helper(&[1], 20);
        explicit_value
      }),
      &[1]
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = sort_widths_helper(&[60, 20, 40, 35], 10);
        explicit_value
      }),
      &[20, 35, 13, 60]
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = sort_widths_helper(&[60, 20, 40, 35], 20);
        explicit_value
      }),
      &[31, 60]
    );
  }

  #[must_use]
  fn sort_widths_helper(widths: &[i32], threshold: i32) -> Result<Vec<i32>, Never> {
    let mut widths2 = UnscaledWidths::new();

    for width in widths {
      widths2.push(*width);
    }

    let Ok(()) = sort_and_quantize_widths(&mut widths2, threshold);

    Ok(widths2.into_iter().collect())
  }

  #[test]
  fn precomputed_style_set() -> Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let coords = &[];
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let Ok(glyph_count) = console_core_number_conversion::wrapped::<_, u32>({
      let maxp = font.maxp()?;
      let Ok(value) = maxp.num_glyphs();
      value
    });
    let Ok(style_map) = GlyphStyleMap::new(glyph_count, &shaper);
    let Ok(style_set) =
      UnscaledStyleMetricsSet::precomputed(&font, coords, ShaperMode::Nominal, &style_map);

    let set = match &style_set {
      UnscaledStyleMetricsSet::Precomputed(entries) => entries,
      #[cfg(feature = "std")]
      UnscaledStyleMetricsSet::Lazy(_) => {
        return Err(console_core_font_reading::ReadError::MalformedData(
          "expected precomputed style metrics",
        ));
      }
    };

    let class = precomputed_style_set_class(set)?;

    assert_eq!(class.name, "CJKV ideographs");
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(set.len());
    assert_eq!(fixed_index, 3);
    Ok(())
  }

  #[cfg(test)]
  fn precomputed_style_set_class(
    set: &[UnscaledStyleMetrics],
  ) -> Result<&StyleClass, console_core_font_reading::ReadError> {
    let Ok(class_ix) = console_core_number_conversion::index({
      let checked_value = set
        .first()
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(checked_value.class_ix);
      migrated_value
    });
    assert_eq!(
      STYLE_CLASSES.get(class_ix).map(|style| style.name),
      Some("Latin")
    );
    let Ok(set_class_ix) = console_core_number_conversion::index({
      let checked_value_2 = set
        .get(1)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(checked_value_2.class_ix);
      migrated_value
    });
    assert_eq!(
      STYLE_CLASSES.get(set_class_ix).map(|style| style.name),
      Some("Hebrew")
    );
    let third = set
      .get(2)
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    let Ok(class) = third.style_class();
    Ok(class)
  }

  #[test]
  fn lazy_style_set() -> Result<(), StyleSetError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)
      .map_err(|_unreadable| StyleSetError::InvalidFixture)?;
    lazy_style_set_with_font(&font)
  }

  #[cfg(test)]
  fn lazy_style_set_with_font(font: &FontRef<'_>) -> Result<(), StyleSetError> {
    let Ok(shaper) = Shaper::new(font, ShaperMode::Nominal);
    let maxp = font
      .maxp()
      .map_err(|_missing| StyleSetError::InvalidFixture)?;
    let Ok(count) = maxp.num_glyphs();
    let Ok(style_map) = GlyphStyleMap::new(u32::from(count), &shaper);
    let Ok(style_set) = UnscaledStyleMetricsSet::lazy(&style_map);
    let all_empty = lazy_set_presence(&style_set)?;
    assert_eq!(all_empty, [false; 3]);

    for (id, name, expected) in [
      (0, "CJKV ideographs", [false, false, true]),
      (1, "Hebrew", [false, true, true]),
      (15, "Latin", [true; 3]),
    ] {
      let Ok(glyph) = GlyphId::new(id);
      let Ok(found) = style_set.get(font, &[], ShaperMode::Nominal, &style_map, glyph);
      let metrics = found.ok_or(StyleSetError::MissingMetrics)?;
      let Ok(class) = console_core_number_conversion::index(metrics.class_ix);
      assert_eq!(STYLE_CLASSES.get(class).map(|style| style.name), Some(name));
      let present = lazy_set_presence(&style_set)?;
      assert_eq!(present, expected);
    }

    Ok(())
  }

  #[derive(Debug)]
  enum StyleSetError {
    InvalidFixture,
    MissingMetrics,
    Precomputed,
    Poisoned,
  }

  fn lazy_set_presence(style_set: &UnscaledStyleMetricsSet) -> Result<Vec<bool>, StyleSetError> {
    let set = match style_set {
      UnscaledStyleMetricsSet::Lazy(entries) => entries,
      UnscaledStyleMetricsSet::Precomputed(_) => return Err(StyleSetError::Precomputed),
    };
    let entries = set.read().map_err(|_poisoned| StyleSetError::Poisoned)?;
    Ok(entries.iter().map(Option::is_some).collect())
  }
}
