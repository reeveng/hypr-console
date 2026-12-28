//! Latin blue values.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_font_reading::array::FontSlice;
use console_core_iteration::reject::*;

use super::{
  super::{
    super::{OutlineGlyphCollection, unscaled::UnscaledOutlineBuf},
    shape::{ShapedCluster, Shaper},
    style::{ScriptGroup, StyleClass},
  },
  ScaledWidth,
};
use crate::{FontRef, MetadataProvider};
use alloc::vec::Vec;
use console_core_font_reading::TableProvider;
use console_core_font_reading::types::F2Dot14;

#[doc = " Maximum number of blue values."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afblue.h#L328>"]
const MAX_BLUES: u8 = 8;

const BLUE_STRING_MAX_LEN: u8 = 51;

#[doc = " Defines the zone(s) that are associated with a blue value."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
#[repr(transparent)]
pub struct BlueZones(u16);

impl BlueZones {
  pub const NONE: Self = Self(0);
  pub const TOP: Self = Self(1 << 1);
  pub const SUB_TOP: Self = Self(1 << 2);
  pub const NEUTRAL: Self = Self(1 << 3);
  pub const ADJUSTMENT: Self = Self(1 << 4);
  pub const X_HEIGHT: Self = Self(1 << 5);
  pub const LONG: Self = Self(1 << 6);
  pub const HORIZONTAL: Self = Self(1 << 2);
  pub const RIGHT: Self = Self::TOP;

  #[must_use]
  pub const fn contains(
    self,
    other: Self,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    use console_core_computer_concepts::BitMask;

    BitMask(self.0).contains(BitMask(other.0))
  }

  #[must_use]
  pub(crate) const fn union(
    self,
    other: Self,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self(self.0 | other.0))
  }

  #[must_use]
  pub(crate) fn is_top_like(
    self,
  ) -> core::result::Result<crate::explicit_answers::TopLikeClass, console_core_never::Never> {
    Ok(crate::explicit_answers::TopLikeClass::from(
      self & (Self::TOP | Self::SUB_TOP) != Self::NONE,
    ))
  }

  #[must_use]
  pub fn is_top(
    self,
  ) -> core::result::Result<crate::explicit_answers::TopClass, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::TOP);

    Ok(crate::explicit_answers::TopClass::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub fn is_sub_top(
    self,
  ) -> core::result::Result<crate::explicit_answers::SubTopClass, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::SUB_TOP);

    Ok(crate::explicit_answers::SubTopClass::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub fn is_neutral(
    self,
  ) -> core::result::Result<crate::explicit_answers::NeutralClass, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::NEUTRAL);

    Ok(crate::explicit_answers::NeutralClass::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub fn is_x_height(
    self,
  ) -> core::result::Result<crate::explicit_answers::XHeightClass, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::X_HEIGHT);

    Ok(crate::explicit_answers::XHeightClass::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub(crate) fn is_long(
    self,
  ) -> core::result::Result<crate::explicit_answers::LongClass, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::LONG);

    Ok(crate::explicit_answers::LongClass::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub(crate) fn is_horizontal(
    self,
  ) -> core::result::Result<crate::explicit_answers::Orientation, console_core_never::Never> {
    let Ok(contains) = self.contains(Self::HORIZONTAL);

    Ok(crate::explicit_answers::Orientation::from(matches!(
      contains,
      crate::explicit_answers::Membership::Included
    )))
  }

  #[must_use]
  pub fn retain_top_like_or_neutral(
    self,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(self & (Self::TOP | Self::SUB_TOP | Self::NEUTRAL))
  }
}

impl core::ops::Not for BlueZones {
  type Output = Self;

  fn not(self) -> Self::Output {
    Self(!self.0)
  }
}

impl core::ops::BitOr for BlueZones {
  type Output = Self;

  fn bitor(self, rhs: Self) -> Self::Output {
    Self(self.0 | rhs.0)
  }
}

impl core::ops::BitOrAssign for BlueZones {
  fn bitor_assign(&mut self, rhs: Self) {
    self.0 |= rhs.0;
  }
}

impl core::ops::BitAnd for BlueZones {
  type Output = Self;

  fn bitand(self, rhs: Self) -> Self::Output {
    Self(self.0 & rhs.0)
  }
}

impl core::ops::BitAndAssign for BlueZones {
  fn bitand_assign(&mut self, rhs: Self) {
    self.0 &= rhs.0;
  }
}

#[doc = " An unscaled alignment zone."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct UnscaledBlue {
  #[doc = " Position of the blue."]
  pub position: i32,
  #[doc = " Overshoot value of the blue."]
  pub overshoot: i32,
  #[doc = " Maximum extent of outlines used to compute this blue."]
  pub ascender: i32,
  #[doc = " Minimum extent of outlines used to compute this blue."]
  pub descender: i32,
  #[doc = " Active zones for this blue."]
  pub zones: BlueZones,
}

pub(crate) type UnscaledBlues = Vec<UnscaledBlue>;

#[doc = " A scaled alignment zone."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct ScaledBlue {
  #[doc = " Scaled position of the blue."]
  pub position: ScaledWidth,
  #[doc = " Scaled overshoot for the blue."]
  pub overshoot: ScaledWidth,
  #[doc = " Active zones for this blue."]
  pub zones: BlueZones,
  #[doc = " True if the blue is active."]
  pub is_active: bool,
}

pub(crate) type ScaledBlues = Vec<ScaledBlue>;

#[doc = " Compute unscaled blues values for each axis."]
#[must_use]
pub(crate) fn compute_unscaled_blues(
  shaper: &Shaper,
  coords: &[F2Dot14],
  style: &StyleClass,
) -> core::result::Result<[UnscaledBlues; 2], console_core_never::Never> {
  Ok(match style.script.group {
    ScriptGroup::Default => [
      Default::default(),
      ({
        let Ok(explicit_value) = compute_default_blues(shaper, coords, style);
        explicit_value
      }),
    ],
    ScriptGroup::Cjk => {
      let Ok(explicit_value) = compute_cjk_blues(shaper, coords, style);
      explicit_value
    }

    ScriptGroup::Indic => Default::default(),
  })
}

#[doc = " Compute unscaled blue values for the default script set."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L314>"]
#[must_use]
fn compute_default_blues(
  shaper: &Shaper,
  coords: &[F2Dot14],
  style: &StyleClass,
) -> core::result::Result<UnscaledBlues, console_core_never::Never> {
  let mut blues = UnscaledBlues::new();
  let Ok(buffers_2) = buffers();
  let (mut outline_buf, mut flats, mut rounds) = buffers_2;
  let (glyphs, units_per_em) = {
    let Ok(shaper_font) = shaper.font();
    let Ok(explicit_value) = things_all_blues_need(shaper_font);
    explicit_value
  };
  let thresholds = BlueThresholds {
    flat: units_per_em.wrapping_div(14),
    length: units_per_em.wrapping_div(25),
    height: units_per_em.wrapping_div(4),
  };
  let Ok(mut cluster_shaper) = shaper.cluster_shaper(style);
  let mut shaped_cluster = ShapedCluster::default();

  for (blue_str, blue_zones) in style.script.blues {
    let mut bounds = BlueBounds {
      ascender: i32::MIN,
      descender: i32::MAX,
    };
    let mut n_flats = 0;
    let mut n_rounds = 0;

    'over_cluster_2_: for cluster in blue_str.split(' ') {
      let Ok(is_top) = blue_zones.is_top();
      let mut extremum = None;
      let Ok(()) = cluster_shaper.shape(cluster, &mut shaped_cluster);

      'inner_for_3: for (glyph, y_offset) in shaped_cluster
        .iter()
        .reject(|g| {
          let Ok(id_u32) = g.id.to_u32();
          id_u32 == 0
        })
        .flat_map(|g| {
          let Ok(glyphs_value) = glyphs.get(g.id);
          let glyph = glyphs_value?;
          Some((glyph, g.y_offset))
        })
      {
        let Ok(()) = outline_buf.clear();

        match glyph.draw_unscaled(coords, None, &mut outline_buf) {
          Err(_unreadable_outline) => continue 'inner_for_3,
          Ok(_) => {}
        }

        let Ok(outline) = outline_buf.as_ref();

        let sample = match bounds.sample(outline, blue_zones, y_offset, &thresholds) {
          Ok(Some(value)) => value,
          Ok(None) => continue 'inner_for_3,
          Err(_outside_contour) => return Ok(blues),
        };
        let best_y_2 = sample.y;
        let is_round = sample.round;

        let improve = match extremum {
          None => true,
          Some((prior, _)) => match is_top {
            crate::explicit_answers::TopClass::Top => best_y_2 > prior,
            crate::explicit_answers::TopClass::Other => best_y_2 < prior,
          },
        };

        match crate::explicit_answers::Flag::from(improve) {
          crate::explicit_answers::Flag::Set => extremum = Some((best_y_2, is_round)),
          crate::explicit_answers::Flag::Clear => {}
        }
      }

      let (best_y_extremum, best_is_round) = match extremum {
        Some(found) => found,
        None => continue 'over_cluster_2_,
      };
      let (samples, count) = match best_is_round {
        crate::explicit_answers::Flag::Set => (&mut rounds, &mut n_rounds),
        crate::explicit_answers::Flag::Clear => (&mut flats, &mut n_flats),
      };

      match samples.font_record_mut(*count) {
        Ok(slot) => *slot = best_y_extremum,
        Err(_full) => return Ok(blues),
      }

      *count = u64::wrapping_add(*count, 1);
    }

    match crate::explicit_answers::Requirements::from(matches!((n_flats, n_rounds), (0, 0))) {
      crate::explicit_answers::Requirements::Met => continue,
      crate::explicit_answers::Requirements::Unmet => {}
    }

    let levels = match blue_values((&mut flats, n_flats), (&mut rounds, n_rounds)) {
      Ok(values) => values,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let Ok(zone) = default_blue(levels, bounds, blue_zones);
    blues.push(zone);
  }

  adjust_overlapping_blues(blues)
}

#[doc = " Given inclusive indices and a contour length, returns true if the segment"]
#[doc = " is of sufficient size to test for bumps when detecting \"long\" Hebrew"]
#[doc = " alignment zones."]
#[must_use]
fn satisfies_min_long_segment_len(
  crate::arguments::ContourSegment {
    first_ix,
    last_ix,
    contour_last,
  }: crate::arguments::ContourSegment,
) -> core::result::Result<crate::explicit_answers::SegmentLength, console_core_never::Never> {
  let inclusive_diff = match ::core::cmp::Ord::cmp(
    &::core::convert::identity(first_ix),
    &::core::convert::identity(last_ix),
  ) {
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => last_ix.wrapping_sub(first_ix),
    ::core::cmp::Ordering::Greater => contour_last
      .wrapping_sub(first_ix)
      .wrapping_add(1)
      .wrapping_add(last_ix),
  };

  Ok(crate::explicit_answers::SegmentLength::from(
    u64::wrapping_add(inclusive_diff, 2) <= contour_last,
  ))
}

#[doc = " Compute unscaled blue values for the CJK script set."]
#[doc = ""]
#[doc = " Note: unlike the default code above, this produces two sets of blues,"]
#[doc = " one for horizontal zones and one for vertical zones, respectively. The"]
#[doc = " horizontal set is currently not generated because this has been"]
#[doc = " disabled in FreeType but the code remains because we may want to revisit"]
#[doc = " in the future."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.c#L277>"]
#[must_use]
fn compute_cjk_blues(
  shaper: &Shaper,
  coords: &[F2Dot14],
  style: &StyleClass,
) -> core::result::Result<[UnscaledBlues; 2], console_core_never::Never> {
  let mut blues = [UnscaledBlues::new(), UnscaledBlues::new()];
  let Ok((mut outline_buf, mut flats, mut fills)) = buffers();
  let Ok(font) = shaper.font();
  let Ok((glyphs, _)) = things_all_blues_need(font);
  let Ok(mut cluster_shaper) = shaper.cluster_shaper(style);
  let mut shaped_cluster = ShapedCluster::default();

  for (blue_str, blue_zones) in style.script.blues {
    let Ok(blue_zones_is_horizontal) = blue_zones.is_horizontal();

    match blue_zones_is_horizontal {
      crate::explicit_answers::Orientation::Horizontal => continue,
      crate::explicit_answers::Orientation::Vertical => {}
    }

    let Ok(top) = blue_zones.is_top();
    let [_, blues_2] = &mut blues;
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(blues_2.len());

    match crate::explicit_answers::Minimum::from(fixed_index >= u64::from(MAX_BLUES)) {
      crate::explicit_answers::Minimum::Reached => continue,
      crate::explicit_answers::Minimum::NotReached => {}
    }

    let mut n_flats = 0;
    let mut n_fills = 0;
    let mut is_fill = true;

    'over_cluster_2: for cluster in blue_str.split(' ') {
      match console_core_computer_concepts::Equality::from(cluster == "|") {
        console_core_computer_concepts::Equality::Equal => {
          is_fill = false;
          continue 'over_cluster_2;
        }
        console_core_computer_concepts::Equality::Unequal => {}
      }

      let Ok(()) = cluster_shaper.shape(cluster, &mut shaped_cluster);

      'over_glyph_3: for glyph in shaped_cluster
        .iter()
        .reject(|g| {
          let Ok(id_u32) = g.id.to_u32();
          id_u32 == 0
        })
        .flat_map(|g| {
          let Ok(explicit_value) = glyphs.get(g.id);
          explicit_value
        })
      {
        let Ok(()) = outline_buf.clear();

        match glyph.draw_unscaled(coords, None, &mut outline_buf) {
          Err(_unreadable_outline) => continue 'over_glyph_3,
          Ok(_) => {}
        }

        let Ok(outline) = outline_buf.as_ref();

        let Ok(len_count) = console_core_number_conversion::fixed_index(outline.points.len());

        match crate::explicit_answers::Maximum::from(len_count <= 2) {
          crate::explicit_answers::Maximum::Within => continue 'over_glyph_3,
          crate::explicit_answers::Maximum::Outside => {}
        }

        let points = outline.points.iter().map(|point| point.y);
        let extreme = match top {
          crate::explicit_answers::TopClass::Top => points.max(),
          crate::explicit_answers::TopClass::Other => points.min(),
        };
        let best_pos = match extreme {
          Some(value) => value,
          None => continue 'over_glyph_3,
        };
        let (values, count) = match Flag::from(is_fill) {
          Flag::Set => (&mut fills, &mut n_fills),
          Flag::Clear => (&mut flats, &mut n_flats),
        };

        match values.font_record_mut(*count) {
          Ok(slot) => *slot = best_pos,
          Err(_out_of_bounds) => return Ok(blues),
        }

        *count = u64::wrapping_add(*count, 1);
      }
    }

    match crate::explicit_answers::Requirements::from(matches!((n_flats, n_fills), (0, 0))) {
      crate::explicit_answers::Requirements::Met => continue,
      crate::explicit_answers::Requirements::Unmet => {}
    }

    let levels = match blue_values((&mut fills, n_fills), (&mut flats, n_flats)) {
      Ok(values) => values,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let Ok((blue_ref, blue_shoot)) = cjk_blue_levels(levels, blue_zones);
    blues_2.push(UnscaledBlue {
      position: blue_ref,
      overshoot: blue_shoot,
      ascender: 0,
      descender: 0,
      zones: *blue_zones & BlueZones::TOP,
    });
  }

  Ok(blues)
}

#[inline(always)]
#[must_use]
fn buffers<T: Copy + Default>() -> core::result::Result<
  (
    UnscaledOutlineBuf,
    [T; match console_core_number_conversion::const_u8_index(BLUE_STRING_MAX_LEN) {
      Ok(size) => size,
    }],
    [T; match console_core_number_conversion::const_u8_index(BLUE_STRING_MAX_LEN) {
      Ok(size) => size,
    }],
  ),
  console_core_never::Never,
> {
  Ok((
    ({
      let Ok(explicit_value) = UnscaledOutlineBuf::new();
      explicit_value
    }),
    [T::default(); match console_core_number_conversion::const_u8_index(BLUE_STRING_MAX_LEN) {
      Ok(size) => size,
    }],
    [T::default(); match console_core_number_conversion::const_u8_index(BLUE_STRING_MAX_LEN) {
      Ok(size) => size,
    }],
  ))
}

#[doc = " A thneed is something everyone needs"]
#[inline(always)]
#[must_use]
fn things_all_blues_need<'a>(
  font: &FontRef<'a>,
) -> core::result::Result<(OutlineGlyphCollection<'a>, i32), console_core_never::Never> {
  Ok((
    font.outline_glyphs(),
    ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>({
        let value = match font.head().map(|head| {
          let Ok(value) = head.units_per_em();
          value
        }) {
          Ok(value) => value,
          Err(_missing_head_table) => Default::default(),
        };
        value
      });
      migrated_value
    }),
  ))
}

#[doc = " Iterator that begins at `start + 1` and cycles through all items"]
#[doc = " of the slice in forward order, ending with `start`."]
#[must_use = "iterators are lazy and must be consumed"]
pub(super) fn cycle_forward<T>(
  items: &[T],
  start: u64,
) -> core::result::Result<impl Iterator<Item = (u64, &T)>, console_core_never::Never> {
  let Ok(len) = console_core_number_conversion::fixed_index(items.len());
  let start_2 = start.wrapping_add(1);

  Ok((0..len).flat_map(move |ix| {
    let real_ix = ix.wrapping_add(start_2).checked_rem(len)?;
    let Ok(position) = console_core_number_conversion::index(real_ix);

    items.get(position).map(|item| (real_ix, item))
  }))
}

#[doc = " Iterator that begins at `start - 1` and cycles through all items"]
#[doc = " of the slice in reverse order, ending with `start`."]
#[must_use = "iterators are lazy and must be consumed"]
pub(super) fn cycle_backward<T>(
  items: &[T],
  start: u64,
) -> core::result::Result<impl Iterator<Item = (u64, &T)>, console_core_never::Never> {
  let Ok(len) = console_core_number_conversion::fixed_index(items.len());

  Ok((0..len).rev().flat_map(move |ix| {
    let real_ix = ix.wrapping_add(start).checked_rem(len)?;
    let Ok(position) = console_core_number_conversion::index(real_ix);

    items.get(position).map(|item| (real_ix, item))
  }))
}

use super::super::super::unscaled::{UnscaledOutlineRef, UnscaledPoint};
use crate::explicit_answers::{
  CurvePosition, Flag, LongClass, NeutralClass, Requirements, SegmentLength,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::ReadError;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;

struct BlueSegment {
  ordinate: i16,
  first: u64,
  last: u64,
  on_first: Option<u64>,
  on_last: Option<u64>,
}

impl BlueSegment {
  fn at(contour: &[UnscaledPoint], index: u64) -> Result<Self, ReadError> {
    let point = contour.font_record(index)?;
    let Ok(curve) = point.is_on_curve();
    let on = match curve {
      CurvePosition::OnCurve => Some(index),
      CurvePosition::OffCurve => None,
    };
    Ok(Self {
      ordinate: point.y,
      first: index,
      last: index,
      on_first: on,
      on_last: on,
    })
  }

  fn include(&mut self, point: &UnscaledPoint, index: u64) -> Result<(), Never> {
    self.last = index;
    let Ok(curve) = point.is_on_curve();

    match curve {
      CurvePosition::OnCurve => {
        self.on_last = Some(index);
        self.on_first = self.on_first.or(Some(index));
      }
      CurvePosition::OffCurve => {}
    }

    Ok(())
  }

  fn around(contour: &[UnscaledPoint], best: u64) -> Result<(Self, u64), ReadError> {
    let origin = contour.font_record(best)?;
    let mut segment = Self::at(contour, best)?;
    let Ok(mut next) = Self::around_cycle_backward(contour, best, origin, &mut segment);
    let Ok(following) = cycle_forward(contour, best);

    for (index, point) in following {
      next = index;
      let Ok(stop) = ends_segment(origin, point);

      match stop {
        Requirements::Met => break,
        Requirements::Unmet => {}
      }

      let Ok(()) = segment.include(point, index);
    }

    Ok((segment, next))
  }

  fn around_cycle_backward(
    contour: &[UnscaledPoint],
    best: u64,
    origin: &UnscaledPoint,
    segment: &mut BlueSegment,
  ) -> Result<u64, Never> {
    let Ok(previous) = cycle_backward(contour, best);

    for (index, point) in previous {
      let Ok(stop) = ends_segment(origin, point);

      match stop {
        Requirements::Met => break,
        Requirements::Unmet => {}
      }

      segment.first = index;
      let Ok(curve) = point.is_on_curve();

      match curve {
        CurvePosition::OnCurve => {
          segment.on_first = Some(index);
          segment.on_last = segment.on_last.or(Some(index));
        }
        CurvePosition::OffCurve => {}
      }
    }

    Ok(0)
  }

  fn roundness(&self, contour: &[UnscaledPoint], threshold: i32) -> Result<Flag, ReadError> {
    match self.on_first.zip(self.on_last) {
      Some((first, last)) => {
        let left = contour.font_record(first)?;
        let right = contour.font_record(last)?;

        match Requirements::from(
          (i32::from(right.x).wrapping_sub(i32::from(left.x))).wrapping_abs() > threshold,
        ) {
          Requirements::Met => return Ok(Flag::Clear),
          Requirements::Unmet => {}
        }
      }
      None => {}
    }

    self.roundness_font_record(contour)
  }

  fn roundness_font_record(&self, contour: &[UnscaledPoint]) -> Result<Flag, ReadError> {
    let left = contour.font_record(self.first)?;
    let right = contour.font_record(self.last)?;
    let Ok(first) = left.is_on_curve();
    let Ok(last) = right.is_on_curve();
    Ok(match (first, last) {
      (CurvePosition::OnCurve, CurvePosition::OnCurve) => Flag::Clear,
      _ => Flag::Set,
    })
  }
}

fn ends_segment(first: &UnscaledPoint, last: &UnscaledPoint) -> Result<Requirements, Never> {
  let dy = i32::from(last.y).wrapping_sub(i32::from(first.y)).abs();
  let dx = i32::from(last.x).wrapping_sub(i32::from(first.x)).abs();
  Ok(match (dy, dx <= 20_i32.wrapping_mul(dy)) {
    (6.., true) => Requirements::Met,
    _ => Requirements::Unmet,
  })
}

struct BlueSearch<'a> {
  contour: &'a [UnscaledPoint],
  initial: BlueSegment,
  next: u64,
  length: i32,
  height: i32,
}

impl BlueSearch<'_> {
  fn find(self, best: u64) -> Result<Option<BlueSegment>, ReadError> {
    let points = self.contour;
    let first = points.font_record(self.initial.first)?;
    let last = points.font_record(self.initial.last)?;
    let Ok(len) = fixed_index(points.len());
    let Ok(enough) = satisfies_min_long_segment_len(crate::arguments::ContourSegment {
      first_ix: self.initial.first,
      last_ix: self.initial.last,
      contour_last: len.wrapping_sub(1),
    });
    let distance = i32::from(last.x).wrapping_sub(i32::from(first.x)).abs();

    match (distance < self.length, enough) {
      (true, SegmentLength::LongEnough) => {}
      _ => return Ok(Some(self.initial)),
    }

    let origin = points.font_record(best)?;
    let Ok(mut previous) = cycle_backward(points, best);
    let left_to_right = match previous.find(|(_, point)| point.x != origin.x) {
      Some((_, prior)) => prior.x < origin.x,
      None => return Ok(None),
    };
    let mut index = self.initial.last;
    let mut candidate = None;

    for _step in 0..=points.len().within_limits_multiply(2) {
      let mut segment = Self::find_segment(points, index, &mut candidate)?;
      let checked_value = index
        .wrapping_add(1)
        .checked_rem(len)
        .ok_or(ReadError::OutOfBounds)?;
      index = checked_value;
      let start = points.font_record(segment.first)?;
      let end = points.font_record(index)?;

      match Requirements::from(
        i32::from(origin.y).wrapping_sub(i32::from(start.y)).abs() > self.height,
      ) {
        Requirements::Met => continue,
        Requirements::Unmet => {}
      }

      let Ok(stop) = ends_segment(start, end);

      match stop {
        Requirements::Met => {}
        Requirements::Unmet => {
          let Ok(()) = segment.include(end, index);
          let dx = i32::from(end.x).wrapping_sub(i32::from(start.x)).abs();

          match ((start.x < end.x) == left_to_right, dx >= self.length) {
            (true, true) => {
              let dy = i32::from(end.y).wrapping_sub(i32::from(start.y)).abs();
              self.extend(&mut segment, dy)?;
              return Ok(Some(segment));
            }
            _ => candidate = Some(segment),
          }
        }
      }

      match Equality::from(index == self.initial.first) {
        Equality::Equal => break,
        Equality::Unequal => {}
      }
    }

    Ok(Some(self.initial))
  }

  fn find_segment(
    points: &[UnscaledPoint],
    index: u64,
    candidate: &mut Option<BlueSegment>,
  ) -> Result<BlueSegment, ReadError> {
    Ok(match candidate.take() {
      Some(found) => found,
      None => BlueSegment::at(points, index)?,
    })
  }

  fn extend(&self, segment: &mut BlueSegment, distance: i32) -> Result<(), ReadError> {
    let points = self.contour;
    let Ok(len) = fixed_index(points.len());
    let start = points.font_record(segment.first)?;
    let next = points.font_record(self.next)?;
    let dx = i32::from(next.x).wrapping_sub(i32::from(start.x)).abs();

    for _step in 0..=len {
      let index = segment
        .last
        .wrapping_add(1)
        .checked_rem(len)
        .ok_or(ReadError::OutOfBounds)?;
      let end = points.font_record(index)?;
      let dy = i32::from(end.y).wrapping_sub(i32::from(start.y)).abs();

      match (dy, dx <= 20_i32.wrapping_mul(distance)) {
        (6.., true) => break,
        _ => {}
      }

      segment.on_last = Some(index);
      let Ok(()) = segment.include(end, index);

      match Equality::from(index == self.initial.first) {
        Equality::Equal => break,
        Equality::Unequal => {}
      }
    }

    Ok(())
  }
}

struct BlueBounds {
  ascender: i32,
  descender: i32,
}

struct BlueSample {
  y: i32,
  round: Flag,
}

impl BlueBounds {
  fn sample(
    &mut self,
    outline: UnscaledOutlineRef<'_>,
    blue_zones: &BlueZones,
    y_offset: i32,
    thresholds: &BlueThresholds,
  ) -> Result<Option<BlueSample>, ReadError> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(outline.points.len());

    match crate::explicit_answers::Maximum::from(fixed_index <= 2) {
      crate::explicit_answers::Maximum::Within => return Ok(None),
      crate::explicit_answers::Maximum::Outside => {}
    }

    let Ok(is_top_like) = blue_zones.is_top_like();
    let mut bounds = (None, self.ascender, self.descender);
    let Ok(best_contour_and_point) =
      outline.find_last_contour(&mut bounds, |(best, high, low), point| {
        let y = i32::from(point.y).wrapping_add(y_offset);
        let (better, upper) = match is_top_like {
          crate::explicit_answers::TopLikeClass::TopLike => {
            let higher = best.is_none_or(|current| point.y > current);
            (higher, higher)
          }
          crate::explicit_answers::TopLikeClass::Other => {
            let lower = best.is_none_or(|current| point.y < current);
            (lower, !lower)
          }
        };

        match crate::explicit_answers::Flag::from(upper) {
          crate::explicit_answers::Flag::Set => *high = (*high).max(y),
          crate::explicit_answers::Flag::Clear => *low = (*low).min(y),
        }

        match crate::explicit_answers::Flag::from(better) {
          crate::explicit_answers::Flag::Set => *best = Some(point.y),
          crate::explicit_answers::Flag::Clear => {}
        }

        better
      });
    let (_best_y, high, low) = bounds;
    self.ascender = high;
    self.descender = low;

    let (best_contour_range, best_point_ix) = match best_contour_and_point {
      Some(point) => point,
      None => return Ok(None),
    };

    let Ok(indices) = console_core_number_conversion::indices(best_contour_range);
    let best_contour = outline.points.get(indices).ok_or(ReadError::OutOfBounds)?;
    let (initial, next) = BlueSegment::around(best_contour, best_point_ix)?;
    let Ok(long) = blue_zones.is_long();
    let segment = match long {
      LongClass::Other => initial,
      LongClass::Long => {
        let search = BlueSearch {
          contour: best_contour,
          initial,
          next,
          length: thresholds.length,
          height: thresholds.height,
        };

        let found_segment = search.find(best_point_ix)?;

        match found_segment {
          Some(found) => found,
          None => return Ok(None),
        }
      }
    };
    let round = segment.roundness(best_contour, thresholds.flat)?;
    let Ok(neutral) = blue_zones.is_neutral();

    Self::sample_with_neutral(segment, round, neutral)
  }

  fn sample_with_neutral(
    segment: BlueSegment,
    round: Flag,
    neutral: NeutralClass,
  ) -> Result<Option<BlueSample>, ReadError> {
    match (round, neutral) {
      (Flag::Set, NeutralClass::Neutral) => return Ok(None),
      _ => {}
    }

    let y = i32::from(segment.ordinate);
    Ok(Some(BlueSample { y, round }))
  }
}

struct BlueThresholds {
  length: i32,
  height: i32,
  flat: i32,
}

fn blue_median<T: Ord + Copy>(values: &mut [T], count: u64) -> Result<Option<i32>, ReadError>
where
  i32: From<T>,
{
  let Ok(prefix) = console_core_number_conversion::indices_to(..count);
  let samples = values.get_mut(prefix).ok_or(ReadError::OutOfBounds)?;
  samples.sort_unstable();

  match count {
    0 => Ok(None),
    _ => {
      let middle = samples.font_record(count.wrapping_div(2))?;
      Ok(Some(i32::from(*middle)))
    }
  }
}

fn blue_values<T: Ord + Copy>(
  reference: (&mut [T], u64),
  overshoot: (&mut [T], u64),
) -> Result<(i32, i32), ReadError>
where
  i32: From<T>,
{
  let base = blue_median(reference.0, reference.1)?;
  let over = blue_median(overshoot.0, overshoot.1)?;

  match (base, over) {
    (Some(a), Some(b)) => Ok((a, b)),
    (Some(value), None) | (None, Some(value)) => Ok((value, value)),
    (None, None) => Err(ReadError::OutOfBounds),
  }
}

fn adjust_overlapping_blues(mut blues: UnscaledBlues) -> Result<UnscaledBlues, Never> {
  let mut sorted_indices: [u64;
    match console_core_number_conversion::const_u8_index(MAX_BLUES) {
      Ok(size) => size,
    }] = core::array::from_fn(|ix| {
    let Ok(value) = console_core_number_conversion::fixed_index(ix);
    value
  });
  let blue_values = blues.as_mut_slice();
  let Ok(len) = console_core_number_conversion::fixed_index(blue_values.len());

  match len {
    0 => return Ok(blues),
    _ => {}
  }

  for i in 1..len {
    'over_j_2: for j in (1..=i).rev() {
      let Ok(sorted_indice) = console_core_number_conversion::index(*match sorted_indices
        .font_record(u64::wrapping_sub(j, 1))
      {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(blues),
      });
      let first = match blue_values.get(sorted_indice) {
        Some(element) => element,
        None => return Ok(blues),
      };
      let Ok(j_position) = console_core_number_conversion::index(j);
      let second = match sorted_indices.get(j_position).and_then(|ix| {
        let Ok(position) = console_core_number_conversion::index(*ix);
        blue_values.get(position)
      }) {
        Some(blue) => blue,
        None => return Ok(blues),
      };
      let Ok(is_top_like) = first.zones.is_top_like();
      let a = {
        let Ok(selected_is_top_like) = prepare_overshoot(first, is_top_like);
        selected_is_top_like
      };
      let Ok(b) = prepare_second_is_top_like(second);

      match crate::explicit_answers::Minimum::from(b >= a) {
        crate::explicit_answers::Minimum::Reached => break 'over_j_2,
        crate::explicit_answers::Minimum::NotReached => {}
      }

      let Ok(pair) = console_core_number_conversion::indices(
        j.within_limits_subtract(1)..j.within_limits_add(1),
      );

      match sorted_indices.get_mut(pair) {
        Some(neighbors) => neighbors.reverse(),
        None => return Ok(blues),
      }
    }
  }

  for i in 0..len.wrapping_sub(1) {
    let index1 = *match sorted_indices.font_record(i) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let index2 = *match sorted_indices.font_record(i.wrapping_add(1)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let first = match blue_values.font_record(index1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let second = match blue_values.font_record(index2) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(blues),
    };
    let Ok(is_top_like) = first.zones.is_top_like();
    let Ok((a, b)) = prepare_is_top_like(first, second, is_top_like);

    match crate::explicit_answers::UpperBound::from(a > b) {
      crate::explicit_answers::UpperBound::Above => {
        let Ok(first_is_top_like) = first.zones.is_top_like();

        let target = match blue_values.font_record_mut(index1) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(blues),
        };

        let Ok(()) = prepare_first_is_top_like(b, first_is_top_like, target);
      }
      crate::explicit_answers::UpperBound::NotAbove => {}
    }
  }

  Ok(blues)
}

fn prepare_overshoot(
  first: &UnscaledBlue,
  is_top_like: crate::explicit_answers::TopLikeClass,
) -> Result<i32, Never> {
  Ok(match is_top_like {
    crate::explicit_answers::TopLikeClass::TopLike => first.position,
    crate::explicit_answers::TopLikeClass::Other => first.overshoot,
  })
}

fn prepare_second_is_top_like(second: &UnscaledBlue) -> Result<i32, Never> {
  let Ok(second_is_top_like) = second.zones.is_top_like();
  Ok(match second_is_top_like {
    crate::explicit_answers::TopLikeClass::TopLike => second.position,
    crate::explicit_answers::TopLikeClass::Other => second.overshoot,
  })
}

fn prepare_is_top_like(
  first: &UnscaledBlue,
  second: &UnscaledBlue,
  is_top_like: crate::explicit_answers::TopLikeClass,
) -> Result<(i32, i32), Never> {
  let a = match is_top_like {
    crate::explicit_answers::TopLikeClass::TopLike => first.overshoot,
    crate::explicit_answers::TopLikeClass::Other => first.position,
  };
  let Ok(second_is_top_like) = second.zones.is_top_like();
  let b = match second_is_top_like {
    crate::explicit_answers::TopLikeClass::TopLike => second.overshoot,
    crate::explicit_answers::TopLikeClass::Other => second.position,
  };
  Ok((a, b))
}

fn prepare_first_is_top_like(
  b: i32,
  first_is_top_like: crate::explicit_answers::TopLikeClass,
  target: &mut UnscaledBlue,
) -> Result<(), Never> {
  match first_is_top_like {
    crate::explicit_answers::TopLikeClass::TopLike => target.overshoot = b,
    crate::explicit_answers::TopLikeClass::Other => target.position = b,
  }

  Ok(())
}

fn default_blue(
  (mut blue_ref, mut blue_shoot): (i32, i32),
  bounds: BlueBounds,
  blue_zones: &BlueZones,
) -> Result<UnscaledBlue, Never> {
  let BlueBounds {
    ascender,
    descender,
  } = bounds;

  match console_core_computer_concepts::Equality::from(blue_shoot == blue_ref) {
    console_core_computer_concepts::Equality::Unequal => {
      let over_ref = blue_shoot > blue_ref;

      let Ok(is_top_like) = blue_zones.is_top_like();

      match crate::explicit_answers::PatternMatch::from(
        matches!(is_top_like, crate::explicit_answers::TopLikeClass::TopLike) ^ over_ref,
      ) {
        crate::explicit_answers::PatternMatch::Matched => {
          let val =
            ::core::primitive::i32::wrapping_div(i32::wrapping_add(blue_shoot, blue_ref), 2);
          blue_ref = val;
          blue_shoot = val;
        }
        crate::explicit_answers::PatternMatch::Mismatched => {}
      }
    }
    console_core_computer_concepts::Equality::Equal => {}
  }

  let mut blue = UnscaledBlue {
    position: blue_ref,
    overshoot: blue_shoot,
    ascender,
    descender,
    zones: ({
      let Ok(explicit_value) = blue_zones.retain_top_like_or_neutral();
      explicit_value
    }),
  };

  let Ok(is_x_height) = blue_zones.is_x_height();

  default_blue_with_is_x_height(&mut blue, is_x_height)
}

fn default_blue_with_is_x_height(
  blue: &mut UnscaledBlue,
  is_x_height: crate::explicit_answers::XHeightClass,
) -> Result<UnscaledBlue, Never> {
  match is_x_height {
    crate::explicit_answers::XHeightClass::XHeight => {
      blue.zones |= BlueZones::ADJUSTMENT;
    }
    crate::explicit_answers::XHeightClass::Other => {}
  }

  Ok(*blue)
}

fn cjk_blue_levels(
  (mut blue_ref, mut blue_shoot): (i32, i32),
  blue_zones: &BlueZones,
) -> Result<(i32, i32), Never> {
  match console_core_computer_concepts::Equality::from(blue_shoot == blue_ref) {
    console_core_computer_concepts::Equality::Unequal => {
      let under_ref = blue_shoot < blue_ref;

      match crate::explicit_answers::PatternMatch::from(
        matches!(
          {
            let Ok(explicit_value) = blue_zones.is_top();
            explicit_value
          },
          crate::explicit_answers::TopClass::Top
        ) ^ under_ref,
      ) {
        crate::explicit_answers::PatternMatch::Matched => {
          blue_ref =
            ::core::primitive::i32::wrapping_div(i32::wrapping_add(blue_shoot, blue_ref), 2);
          blue_shoot = blue_ref;
        }
        crate::explicit_answers::PatternMatch::Mismatched => {}
      }
    }
    console_core_computer_concepts::Equality::Equal => {}
  }

  Ok((blue_ref, blue_shoot))
}

#[cfg(test)]
mod tests {
  use crate::outline::autohint::metrics::BlueZones;

  use super::{
    super::super::shape::{Shaper, ShaperMode},
    UnscaledBlue, satisfies_min_long_segment_len,
  };
  use console_core_font_reading::FontRef;

  #[test]
  fn latin_blues() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let style = super::StyleClass::LATN;
    let Ok(blues) = super::compute_default_blues(&shaper, &[], style);
    let values = blues.as_slice();
    let expected = [
      UnscaledBlue {
        position: 714,
        overshoot: 725,
        ascender: 725,
        descender: -230,
        zones: BlueZones::TOP,
      },
      UnscaledBlue {
        position: 0,
        overshoot: -10,
        ascender: 725,
        descender: -10,
        zones: BlueZones::default(),
      },
      UnscaledBlue {
        position: 760,
        overshoot: 760,
        ascender: 770,
        descender: -240,
        zones: BlueZones::TOP,
      },
      UnscaledBlue {
        position: 536,
        overshoot: 546,
        ascender: 546,
        descender: -10,
        zones: BlueZones::TOP | BlueZones::ADJUSTMENT,
      },
      UnscaledBlue {
        position: 0,
        overshoot: -10,
        ascender: 546,
        descender: -10,
        zones: BlueZones::default(),
      },
      UnscaledBlue {
        position: -240,
        overshoot: -240,
        ascender: 760,
        descender: -240,
        zones: BlueZones::default(),
      },
    ];
    assert_eq!(values, &expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn hebrew_long_blues() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);

    let style = super::StyleClass::HEBR;
    let Ok(blues) = super::compute_default_blues(&shaper, &[], style);
    let values = blues.as_slice();
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(values.len());
    assert_eq!(fixed_index, 3);
    let expected = [
      UnscaledBlue {
        position: 592,
        overshoot: 592,
        ascender: 647,
        descender: -240,
        zones: BlueZones::TOP,
      },
      UnscaledBlue {
        position: 0,
        overshoot: -9,
        ascender: 647,
        descender: -9,
        zones: BlueZones::default(),
      },
      UnscaledBlue {
        position: -240,
        overshoot: -240,
        ascender: 647,
        descender: -240,
        zones: BlueZones::default(),
      },
    ];
    assert_eq!(values, &expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cjk_blues() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let style = super::StyleClass::HANI;
    let Ok(blues) = super::compute_cjk_blues(&shaper, &[], style);
    let values = (*match &blues {
      [_, element, ..] => element,
    })
    .as_slice();
    let expected = [
      UnscaledBlue {
        position: 837,
        overshoot: 824,
        ascender: 0,
        descender: 0,
        zones: BlueZones::TOP,
      },
      UnscaledBlue {
        position: -78,
        overshoot: -66,
        ascender: 0,
        descender: 0,
        zones: BlueZones::default(),
      },
    ];
    assert_eq!(values, &expected);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn c2sc_shaped_blues() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIF_AUTOHINT_SHAPING)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::BestEffort);
    let style = super::StyleClass::LATN_C2SC;
    let Ok(blues) = super::compute_default_blues(&shaper, &[], style);
    let values = blues.as_slice();

    let expected = [
      UnscaledBlue {
        position: 571,
        overshoot: 571,
        ascender: 571,
        descender: 0,
        zones: BlueZones::TOP,
      },
      UnscaledBlue {
        position: 0,
        overshoot: 0,
        ascender: 571,
        descender: 0,
        zones: BlueZones::default(),
      },
    ];
    assert_eq!(values, &expected);
    ::core::result::Result::Ok(())
  }

  #[doc = " Avoid subtraction overflow raised in"]
  #[doc = " <https://github.com/googlefonts/fontations/issues/1218>"]
  #[test]
  fn long_segment_len_avoid_overflow() {
    assert!(matches!(
      {
        let Ok(explicit_value) =
          satisfies_min_long_segment_len(crate::arguments::ContourSegment {
            first_ix: 22,
            last_ix: 0,
            contour_last: 22,
          });
        explicit_value
      },
      crate::explicit_answers::SegmentLength::LongEnough
    ));
  }

  #[test]
  fn cycle_iter_forward() {
    let items = [0, 1, 2, 3, 4, 5, 6, 7];
    let from_5 = ({
      let Ok(explicit_value) = super::cycle_forward(&items, 5);
      explicit_value
    })
    .map(|(_, val)| *val)
    .collect::<Vec<_>>();
    assert_eq!(from_5, &[6, 7, 0, 1, 2, 3, 4, 5]);
    let from_last = ({
      let Ok(explicit_value) = super::cycle_forward(&items, 7);
      explicit_value
    })
    .map(|(_, val)| *val)
    .collect::<Vec<_>>();
    assert_eq!(from_last, &items);

    let Ok(_) = console_core_number_conversion::fixed_index(
      ({
        let Ok(explicit_value) = super::cycle_forward::<i32>(&[], 5);
        explicit_value
      })
      .count(),
    );
  }

  #[test]
  fn cycle_iter_backward() {
    let items = [0, 1, 2, 3, 4, 5, 6, 7];
    let from_5 = ({
      let Ok(explicit_value) = super::cycle_backward(&items, 5);
      explicit_value
    })
    .map(|(_, val)| *val)
    .collect::<Vec<_>>();
    assert_eq!(from_5, &[4, 3, 2, 1, 0, 7, 6, 5]);
    let from_0 = ({
      let Ok(explicit_value) = super::cycle_backward(&items, 0);
      explicit_value
    })
    .map(|(_, val)| *val)
    .collect::<Vec<_>>();
    assert_eq!(from_0, &[7, 6, 5, 4, 3, 2, 1, 0]);

    let Ok(_) = console_core_number_conversion::fixed_index(
      ({
        let Ok(explicit_value) = super::cycle_backward::<i32>(&[], 5);
        explicit_value
      })
      .count(),
    );
  }
}
