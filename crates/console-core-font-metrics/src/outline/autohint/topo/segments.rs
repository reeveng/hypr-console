//! Segment computation and linking.
//!
//! A segment is a series of at least two consecutive points that are
//! appropriately aligned along a coordinate axis.
//!
//! The linking stage associates pairs of segments to form stems and
//! identifies serifs with a post-process pass.

use crate::explicit_answers::{
  AxisComparison, CurvePosition, DirectionRelation, Flag, LowerBound, Minimum, PatternMatch,
  Requirements, SegmentBuild, UpperBound,
};
use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_iteration::reject::*;
use console_core_never::Never;

use super::super::{
  derived_constant,
  metrics::fixed_div,
  outline::Outline,
  style::ScriptGroup,
  topo::{Axis, Dimension, Segment, TopoFlags},
};
use console_core_font_reading::tables::glyf::PointFlags;

const MAX_SCORE: i32 = 32000;
const MIN_SCORE: i32 = -32000;

#[doc = " Computes segments for the Latin writing system."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1537>"]
pub(crate) fn compute_segments(
  outline: &mut Outline,
  axis: &mut Axis,
  _group: ScriptGroup,
) -> core::result::Result<SegmentBuild, Never> {
  let Ok(()) = assign_point_uvs(outline, axis.dim);

  {
    let Ok(explicit_value) = build_segments(outline, axis);

    match explicit_value {
      SegmentBuild::Incomplete => {
        return Ok(SegmentBuild::from(false));
      }
      SegmentBuild::Complete => {}
    }
  }

  let Ok(()) = adjust_segment_heights(outline, axis);

  Ok(SegmentBuild::from(true))
}

#[doc = " Link segments to form stems and serifs."]
#[doc = ""]
#[doc = " If `max_width` is provided, use it to refine the scoring function."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1990>"]
pub(crate) fn link_segments(
  outline: &Outline,
  axis: &mut Axis,
  scale: i32,
  group: ScriptGroup,
  max_width: Option<i32>,
) -> core::result::Result<(), Never> {
  match Equality::from(group == ScriptGroup::Default) {
    Equality::Equal => {
      let Ok(()) = link_segments_default(outline, axis, max_width);
    }
    Equality::Unequal => {
      let Ok(explicit_value) = link_segments_cjk(outline, axis, scale);
      explicit_value
    }
  };

  Ok(())
}

#[doc = " Link segments to form stems and serifs."]
#[doc = ""]
#[doc = " If `max_width` is provided, use it to refine the scoring function."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1990>"]
fn link_segments_default(
  outline: &Outline,
  axis: &mut Axis,
  max_width: Option<i32>,
) -> core::result::Result<(), Never> {
  let Ok(max_width_2) = link_segments_default_max_width(max_width);

  let Ok(length) = derived_constant(crate::arguments::DesignConstant {
    units_per_em: outline.units_per_em,
    value: 8,
  });
  let len_threshold = length.max(1);

  let Ok(len_score) = derived_constant(crate::arguments::DesignConstant {
    units_per_em: outline.units_per_em,
    value: 6000,
  });

  let dist_score = 3000;

  let segments = axis.segments.as_mut_slice();

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(segments.len());

  for ix1 in 0..fixed_index {
    let seg1 = *match segments.font_record(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match Equality::from(seg1.dir == axis.major_dir) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let Ok(pos1) = console_core_number_conversion::wrapped::<_, i32>(seg1.pos);

    let Ok(ix2_limit) = console_core_number_conversion::fixed_index(segments.len());

    'candidates: for ix2 in 0..ix2_limit {
      let seg1_2 = *match segments.font_record(ix1) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let seg2 = *match segments.font_record(ix2) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let Ok(pos2) = console_core_number_conversion::wrapped::<_, i32>(seg2.pos);

      let Ok(is_opposite) = seg1_2.dir.is_opposite(seg2.dir);

      match (is_opposite, pos2 > pos1) {
        (DirectionRelation::Opposite, true) => {}
        _ => continue 'candidates,
      }

      let Ok(min) =
        console_core_number_conversion::wrapped::<_, i32>(seg1_2.min_coord.max(seg2.min_coord));
      let Ok(max) =
        console_core_number_conversion::wrapped::<_, i32>(seg1_2.max_coord.min(seg2.max_coord));

      let len = i32::wrapping_sub(max, min);

      match Minimum::from(len >= len_threshold) {
        Minimum::NotReached => continue 'candidates,
        Minimum::Reached => {}
      }

      let dist = i32::wrapping_sub(pos2, pos1);
      let dist_demerit = match max_width_2 {
        0 => dist,
        _ => {
          let delta = i32::wrapping_sub(
            match dist.wrapping_shl(10).checked_div(max_width_2) {
              Some(ratio) => ratio,
              None => continue 'candidates,
            },
            i32::wrapping_shl(1, 10_u32),
          );

          match delta {
            ..=0 => 0,
            1..=10_000 => delta.wrapping_mul(delta).wrapping_div(dist_score),
            _ => MAX_SCORE,
          }
        }
      };
      let penalty = match len_score.checked_div(len) {
        Some(amount) => amount,
        None => continue 'candidates,
      };
      let score = i32::wrapping_add(dist_demerit, penalty);

      match LowerBound::from(score < seg1_2.score) {
        LowerBound::Below => {
          let seg1_3 = match segments.font_record_mut(ix1) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          };
          seg1_3.score = score;
          let Ok(ix2_u16) = console_core_number_conversion::wrapped::<_, u16>(ix2);
          seg1_3.link_ix = Some(ix2_u16);
        }
        LowerBound::NotBelow => {}
      }

      match LowerBound::from(score < seg2.score) {
        LowerBound::Below => {
          let seg2_2 = match segments.font_record_mut(ix2) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          };
          seg2_2.score = score;
          let Ok(ix1_u16) = console_core_number_conversion::wrapped::<_, u16>(ix1);
          seg2_2.link_ix = Some(ix1_u16);
        }
        LowerBound::NotBelow => {}
      }
    }
  }

  for ix1 in 0..fixed_index {
    let ix2 = match match segments.font_record(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    }
    .link_ix
    {
      Some(ix2) => ix2,
      None => continue,
    };
    let seg2_link = match segments.font_record(u64::from(ix2)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    }
    .link_ix;

    let Ok(ix1_u16_2) = console_core_number_conversion::wrapped::<_, u16>(ix1);

    match Equality::from(seg2_link == Some(ix1_u16_2)) {
      Equality::Unequal => {
        let seg1 = match segments.font_record_mut(ix1) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };
        seg1.link_ix = None;
        seg1.serif_ix = seg2_link;
      }
      Equality::Equal => {}
    }
  }

  Ok(())
}

fn link_segments_default_max_width(max_width: Option<i32>) -> Result<i32, Never> {
  Ok(match max_width {
    Some(present) => present,
    None => 0,
  })
}

#[doc = " Link segments to form stems and serifs for the CJK script group."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.c#L848>"]
fn link_segments_cjk(
  outline: &Outline,
  axis: &mut Axis,
  scale: i32,
) -> core::result::Result<(), Never> {
  let Ok(len_threshold) = derived_constant(crate::arguments::DesignConstant {
    units_per_em: outline.units_per_em,
    value: 8,
  });
  let Ok(dist_threshold) = fixed_div(crate::arguments::FixedQuotient {
    numerator: i32::wrapping_mul(64, 3),
    denominator: scale,
  });

  let segments = axis.segments.as_mut_slice();

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(segments.len());

  for ix1 in 0..fixed_index {
    let seg1 = *match segments.font_record(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match Equality::from(seg1.dir == axis.major_dir) {
      Equality::Unequal => continue,
      Equality::Equal => {}
    }

    let Ok(pos1) = console_core_number_conversion::wrapped::<_, i32>(seg1.pos);

    let Ok(ix2_limit) = console_core_number_conversion::fixed_index(segments.len());

    'over_ix2_2: for ix2 in 0..ix2_limit {
      let seg1_2 = *match segments.font_record(ix1) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let seg2 = *match segments.font_record(ix2) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };

      let Ok(relation) = seg1_2.dir.is_opposite(seg2.dir);

      match (ix1 == ix2, relation) {
        (false, DirectionRelation::Opposite) => {}
        _ => continue 'over_ix2_2,
      }

      let Ok(pos2) = console_core_number_conversion::wrapped::<_, i32>(seg2.pos);
      let dist = i32::wrapping_sub(pos2, pos1);

      match LowerBound::from(dist < 0) {
        LowerBound::Below => continue 'over_ix2_2,
        LowerBound::NotBelow => {}
      }

      let Ok(min) =
        console_core_number_conversion::wrapped::<_, i32>(seg1_2.min_coord.max(seg2.min_coord));
      let Ok(max) =
        console_core_number_conversion::wrapped::<_, i32>(seg1_2.max_coord.min(seg2.max_coord));

      let len = i32::wrapping_sub(max, min);

      match Minimum::from(len >= len_threshold) {
        Minimum::NotReached => continue 'over_ix2_2,
        Minimum::Reached => {}
      }

      let check_seg = |seg: &Segment| {
        let distance = dist.wrapping_mul(8);

        matches!(
          (
            distance < seg.score.wrapping_mul(9),
            distance < seg.score.wrapping_mul(7),
            seg.len < len
          ),
          (true, true, _) | (true, _, true)
        )
      };

      match PatternMatch::from(check_seg(&seg1_2)) {
        PatternMatch::Matched => {
          let seg = match segments.font_record_mut(ix1) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          };
          seg.score = dist;
          seg.len = len;
          let Ok(ix2_u16) = console_core_number_conversion::wrapped::<_, u16>(ix2);
          seg.link_ix = Some(ix2_u16);
        }
        PatternMatch::Mismatched => {}
      }

      match PatternMatch::from(check_seg(&seg2)) {
        PatternMatch::Matched => {
          let seg = match segments.font_record_mut(ix2) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          };
          seg.score = dist;
          seg.len = len;
          let Ok(ix1_u16) = console_core_number_conversion::wrapped::<_, u16>(ix1);
          seg.link_ix = Some(ix1_u16);
        }
        PatternMatch::Mismatched => {}
      }
    }
  }

  resolve_cjk_serifs(segments, dist_threshold)
}

#[doc = " Set the (u, v) values to font unit coords for each point depending"]
#[doc = " on the axis dimension."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1562>"]
fn assign_point_uvs(outline: &mut Outline, dim: Dimension) -> core::result::Result<(), Never> {
  match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      for point in &mut outline.points {
        point.u = point.fx;
        point.v = point.fy;
      }
    }
    Equality::Unequal => {
      for point in &mut outline.points {
        point.u = point.fy;
        point.v = point.fx;
      }
    }
  };

  Ok(())
}

#[doc = " Build the set of segments for each contour."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1588>"]
fn build_segments(
  outline: &mut Outline,
  axis: &mut Axis,
) -> core::result::Result<SegmentBuild, Never> {
  let flat_threshold = i32::wrapping_div(outline.units_per_em, 14);
  axis.segments.clear();
  let Ok(major_dir) = axis.major_dir.normalize();
  let points = outline.points.as_slice();

  for contour in &outline.contours {
    let mut builder = SegmentBuilder {
      state: State::default(),
      prev_state: State::default(),
      prev_segment_ix: None,
      segment_ix: 0,
      segment_dir: major_dir,
      flat_threshold,
    };

    match builder.build(axis, points, contour, major_dir) {
      Ok(()) => {}
      Err(_incomplete) => return Ok(SegmentBuild::Incomplete),
    }
  }

  Ok(SegmentBuild::Complete)
}

#[doc = " Slightly increase the height of segments when it makes sense to better"]
#[doc = " detect and ignore serifs."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L1933>"]
fn adjust_segment_heights(
  outline: &mut Outline,
  axis: &mut Axis,
) -> core::result::Result<(), Never> {
  let points = outline.points.as_slice();

  for segment in &mut axis.segments {
    let (first, last) = match (segment.first_point(points), segment.last_point(points)) {
      (Ok(Some(first)), Ok(Some(last))) => (first, last),
      _ => continue,
    };

    fn adjust_height(
      segment: &mut Segment,
      crate::arguments::SegmentHeights {
        first: v1,
        last: v2,
      }: crate::arguments::SegmentHeights,
    ) -> core::result::Result<(), Never> {
      segment.height = {
        let Ok(migrated_value) =
          console_core_number_conversion::wrapped::<_, i16>(i32::wrapping_add(
            {
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, i32>(segment.height);
              migrated_value
            },
            i32::wrapping_shr(i32::wrapping_sub(v1, v2), 1_u32),
          ));
        migrated_value
      };

      Ok(())
    }

    let Ok(first_prev) = console_core_number_conversion::index({
      let Ok(explicit_value) = first.prev();
      explicit_value
    });
    let prev = match points.get(first_prev) {
      Some(element) => element,
      None => return Ok(()),
    };
    let Ok(last_next) = console_core_number_conversion::index({
      let Ok(explicit_value) = last.next();
      explicit_value
    });
    let next = match points.get(last_next) {
      Some(element) => element,
      None => return Ok(()),
    };

    match LowerBound::from(first.v < last.v) {
      LowerBound::Below => {
        match LowerBound::from(prev.v < first.v) {
          LowerBound::Below => {
            let Ok(()) = adjust_height(
              segment,
              crate::arguments::SegmentHeights {
                first: first.v,
                last: prev.v,
              },
            );
          }
          LowerBound::NotBelow => {}
        }

        match UpperBound::from(next.v > last.v) {
          UpperBound::Above => {
            let Ok(()) = adjust_height(
              segment,
              crate::arguments::SegmentHeights {
                first: next.v,
                last: last.v,
              },
            );
          }
          UpperBound::NotAbove => {}
        }
      }
      LowerBound::NotBelow => {
        match UpperBound::from(prev.v > first.v) {
          UpperBound::Above => {
            let Ok(()) = adjust_height(
              segment,
              crate::arguments::SegmentHeights {
                first: prev.v,
                last: first.v,
              },
            );
          }
          UpperBound::NotAbove => {}
        }

        match LowerBound::from(next.v < last.v) {
          LowerBound::Below => {
            let Ok(()) = adjust_height(
              segment,
              crate::arguments::SegmentHeights {
                first: last.v,
                last: next.v,
              },
            );
          }
          LowerBound::NotBelow => {}
        }
      }
    }
  }

  Ok(())
}

#[doc = " Performs the additional step of detecting round segments for the CJK script"]
#[doc = " group."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.c#L818>"]
fn _detect_round_segments_cjk(
  outline: &mut Outline,
  axis: &mut Axis,
) -> core::result::Result<(), Never> {
  let points = outline.points.as_slice();

  for segment in &mut axis.segments {
    segment.flags &= !TopoFlags::ROUND;
    let Ok(mut point_ix) = segment.first();
    let last_ix = {
      let Ok(explicit_value) = segment.last();
      explicit_value
    };
    let first_point = match points.font_record(point_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    let Ok(first_point_is_on_curve) = first_point.is_on_curve();
    let mut previous_curve = first_point_is_on_curve;
    point_ix = {
      let Ok(explicit_value) = first_point.next();
      explicit_value
    };

    let Ok(contour_steps_next) = console_core_number_conversion::fixed_index(points.len());

    'inner_loop_2: for _step in 0..contour_steps_next {
      let point = match points.font_record(point_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let Ok(point_is_on_curve) = point.is_on_curve();

      match (previous_curve, point_is_on_curve) {
        (CurvePosition::OnCurve, CurvePosition::OnCurve) => break 'inner_loop_2,
        _ => previous_curve = point_is_on_curve,
      }

      point_ix = {
        let Ok(explicit_value) = point.next();
        explicit_value
      };

      match Equality::from(point_ix == last_ix) {
        Equality::Equal => {
          segment.flags |= TopoFlags::ROUND;
          break 'inner_loop_2;
        }
        Equality::Unequal => {}
      }
    }
  }

  Ok(())
}

#[doc = " Capture current and previous state while computing segments."]
#[doc = ""]
#[doc = " Values measured along a segment (point.v) are called \"coordinates\" and"]
#[doc = " values orthogonal to it (point.u) are called \"positions\""]
#[derive(Copy, Clone)]
struct State {
  min_pos: i32,
  max_pos: i32,
  min_coord: i32,
  max_coord: i32,
  min_flags: PointFlags,
  max_flags: PointFlags,
  min_on_coord: i32,
  max_on_coord: i32,
}

impl Default for State {
  fn default() -> Self {
    Self {
      min_pos: MAX_SCORE,
      max_pos: MIN_SCORE,
      min_coord: MAX_SCORE,
      max_coord: MIN_SCORE,
      min_flags: PointFlags::default(),
      max_flags: PointFlags::default(),
      min_on_coord: MAX_SCORE,
      max_on_coord: MIN_SCORE,
    }
  }
}

impl State {
  fn apply_to_segment(
    &self,
    segment: &mut Segment,
    flat_threshold: i32,
  ) -> core::result::Result<(), Never> {
    segment.pos = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(
        i32::wrapping_shr(i32::wrapping_add(self.min_pos, self.max_pos), 1_u32),
      );
      migrated_value
    };
    segment.delta = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(
        i32::wrapping_shr(i32::wrapping_sub(self.max_pos, self.min_pos), 1_u32),
      );
      migrated_value
    };

    let span = self.max_on_coord.wrapping_sub(self.min_on_coord);

    match (
      {
        let Ok(parsed) = self.min_flags.curve_membership();
        parsed
      },
      {
        let Ok(parsed) = self.max_flags.curve_membership();
        parsed
      },
      span < flat_threshold,
    ) {
      (
        console_core_font_reading::tables::glyf::CurveMembership::OnCurve,
        console_core_font_reading::tables::glyf::CurveMembership::OnCurve,
        _,
      ) => {}
      (_, _, true) => segment.flags |= TopoFlags::ROUND,
      _ => {}
    }

    segment.min_coord = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(self.min_coord);
      migrated_value
    };
    segment.max_coord = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(self.max_coord);
      migrated_value
    };
    segment.height = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i16>(
        i32::wrapping_sub(self.max_coord, self.min_coord),
      );
      migrated_value
    };

    Ok(())
  }
}

fn resolve_cjk_serifs(segments: &mut [Segment], dist_threshold: i32) -> Result<(), Never> {
  let Ok(ix1_limit) = console_core_number_conversion::fixed_index(segments.len());

  for ix1 in 0..ix1_limit {
    let seg1 = *match segments.font_record(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match Minimum::from(seg1.score >= dist_threshold) {
      Minimum::Reached => continue,
      Minimum::NotReached => {}
    }

    let Ok(seg1_link) = seg1.link(segments);
    let link1 = match seg1_link.copied() {
      Some(link1) => link1,
      None => continue,
    };

    let link1_ix = {
      let Ok(migrated_value) =
        console_core_number_conversion::wrapped::<_, u64>(match seg1.link_ix {
          Some(index) => index,
          None => continue,
        });
      migrated_value
    };

    let Ok(ix1_u16_2) = console_core_number_conversion::wrapped::<_, u16>(ix1);

    match (link1.link_ix == Some(ix1_u16_2), link1.pos > seg1.pos) {
      (true, true) => {}
      _ => continue,
    }

    let Ok(ix2_limit) = console_core_number_conversion::fixed_index(segments.len());

    'over_ix2_2: for ix2 in 0..ix2_limit {
      let seg2 = *match segments.font_record(ix2) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };

      match (seg2.pos <= seg1.pos, ix1 != ix2) {
        (true, true) => {}
        _ => continue 'over_ix2_2,
      }

      let Ok(seg2_link) = seg2.link(segments);
      let link2 = match seg2_link.copied() {
        Some(link2) => link2,
        None => continue 'over_ix2_2,
      };

      let Ok(ix2_u16_2) = console_core_number_conversion::wrapped::<_, u16>(ix2);

      match (link2.link_ix == Some(ix2_u16_2), link2.pos >= link1.pos) {
        (true, true) => {}
        _ => continue 'over_ix2_2,
      }

      match Requirements::from((&seg1.pos, &link1.pos) == (&seg2.pos, &link2.pos)) {
        Requirements::Met => continue 'over_ix2_2,
        Requirements::Unmet => {}
      }

      match (
        seg2.score > seg1.score,
        seg2.score < seg1.score.wrapping_mul(4),
      ) {
        (true, true) => {}
        _ => continue 'over_ix2_2,
      }

      match Minimum::from(seg1.len >= i32::wrapping_mul(seg2.len, 3)) {
        Minimum::Reached => {
          let linked = match seg2.link_ix {
            Some(index) => index,
            None => continue 'over_ix2_2,
          };
          let Ok(link2_ix) = console_core_number_conversion::wrapped::<_, u64>(linked);

          let Ok(()) = remap_serifs(segments, (ix2, link1_ix), (link2_ix, ix1));
        }
        Minimum::NotReached => {
          match segments.font_record_mut(ix1) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          }
          .link_ix = None;
          match segments.font_record_mut(link1_ix) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          }
          .link_ix = None;
          break 'over_ix2_2;
        }
      }
    }
  }

  let Ok(ix1_limit_2) = console_core_number_conversion::fixed_index(segments.len());

  for ix1 in 0..ix1_limit_2 {
    let seg1 = *match segments.font_record(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    let Ok(seg1_link_2) = seg1.link(segments);
    let seg2 = match seg1_link_2.copied() {
      Some(seg2) => seg2,
      None => continue,
    };

    let Ok(ix1_u16_4) = console_core_number_conversion::wrapped::<_, u16>(ix1);

    match Equality::from(seg2.link_ix == Some(ix1_u16_4)) {
      Equality::Equal => continue,
      Equality::Unequal => {}
    }

    match segments.font_record_mut(ix1) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    }
    .link_ix = None;

    match (
      seg2.score < dist_threshold,
      seg1.score < seg2.score.wrapping_mul(4),
    ) {
      (true, _) | (_, true) => {
        match segments.font_record_mut(ix1) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        }
        .serif_ix = seg2.link_ix;
      }
      (false, false) => {}
    }
  }

  Ok(())
}

fn remap_serifs(
  segments: &mut [Segment],
  (ix2, link1_ix): (u64, u64),
  (link2_ix, ix1): (u64, u64),
) -> Result<(), Never> {
  for seg in segments.iter_mut() {
    let link_ix = seg.link_ix;

    let Ok(ix2_u16_3) = console_core_number_conversion::wrapped::<_, u16>(ix2);

    match Equality::from(link_ix == Some(ix2_u16_3)) {
      Equality::Equal => {
        seg.link_ix = None;
        let Ok(link1_ix_u16) = console_core_number_conversion::wrapped::<_, u16>(link1_ix);
        seg.serif_ix = Some(link1_ix_u16);
      }
      Equality::Unequal => {
        let Ok(link2_ix_u16) = console_core_number_conversion::wrapped::<_, u16>(link2_ix);

        match Equality::from(link_ix == Some(link2_ix_u16)) {
          Equality::Unequal => continue,
          Equality::Equal => {}
        }

        seg.link_ix = None;
        let Ok(ix1_u16_3) = console_core_number_conversion::wrapped::<_, u16>(ix1);
        seg.serif_ix = Some(ix1_u16_3);
      }
    }
  }

  Ok(())
}

use super::super::outline::{Contour, Direction, HintPoint};
use console_core_font_reading::ReadError;

struct SegmentBuilder {
  state: State,
  prev_state: State,
  prev_segment_ix: Option<u64>,
  segment_ix: u64,
  segment_dir: Direction,
  flat_threshold: i32,
}

impl SegmentBuilder {
  fn build(
    &mut self,
    axis: &mut Axis,
    points: &[HintPoint],
    contour: &Contour,
    major_dir: Direction,
  ) -> Result<(), ReadError> {
    let Ok(range) = contour.range();
    let single = Flag::from(range.end.within_limits_subtract(range.start) == 1);
    let start = contour_start(points, contour, major_dir)?;
    let mut point_ix = start;
    let mut on_edge = Flag::Clear;
    let mut visited_start = false;

    for _step in 0..=points.len().within_limits_multiply(2) {
      let point = points.font_record(point_ix)?;

      match on_edge {
        Flag::Set => {
          let Ok(()) = self.include(point);
          let at_start = point_ix == start;

          match (at_start, point.out_dir == self.segment_dir) {
            (false, true) => {}
            _ => {
              self.finish(axis, points, point, point_ix)?;
              on_edge = Flag::Clear;
            }
          }
        }
        Flag::Clear => {}
      }

      match Equality::from(point_ix == start) {
        Equality::Equal => match Flag::from(visited_start) {
          Flag::Set => break,
          Flag::Clear => visited_start = true,
        },
        Equality::Unequal => {}
      }

      let Ok(same) = point.out_dir.is_same_axis(major_dir);

      match (on_edge, same, single) {
        (Flag::Clear, AxisComparison::Same, _) | (Flag::Clear, _, Flag::Set) => {
          let checked_value = self.start(axis, point, point_ix, single)?;
          on_edge = checked_value;
        }
        _ => {}
      }

      let Ok(next) = contour.next(point_ix);
      point_ix = next;
    }

    Ok(())
  }

  fn include(&mut self, point: &HintPoint) -> Result<(), Never> {
    self.state.min_pos = self.state.min_pos.min(point.u);
    self.state.max_pos = self.state.max_pos.max(point.u);

    let v = point.v;

    match LowerBound::from(v < self.state.min_coord) {
      LowerBound::Below => {
        self.state.min_coord = v;
        self.state.min_flags = point.flags;
      }
      LowerBound::NotBelow => {}
    }

    let Ok(is_on_curve) = self.include_is_on_curve(point, v);

    match is_on_curve {
      CurvePosition::OnCurve => {
        self.state.min_on_coord = self.state.min_on_coord.min(point.v);
        self.state.max_on_coord = self.state.max_on_coord.max(point.v);
      }
      CurvePosition::OffCurve => {}
    }

    Ok(())
  }

  fn include_is_on_curve(&mut self, point: &HintPoint, v: i32) -> Result<CurvePosition, Never> {
    match UpperBound::from(v > self.state.max_coord) {
      UpperBound::Above => {
        self.state.max_coord = v;
        self.state.max_flags = point.flags;
      }
      UpperBound::NotAbove => {}
    }

    point.is_on_curve()
  }

  fn start(
    &mut self,
    axis: &mut Axis,
    point: &HintPoint,
    point_ix: u64,
    single: Flag,
  ) -> Result<Flag, ReadError> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.segments.len());

    match UpperBound::from(fixed_index > 1000) {
      UpperBound::Above => {
        axis.segments.clear();
        return Err(ReadError::OutOfBounds);
      }
      UpperBound::NotAbove => {}
    }

    let Ok(len_count) = console_core_number_conversion::fixed_index(axis.segments.len());
    self.segment_ix = len_count;
    self.segment_dir = point.out_dir;
    let Ok(point_ix_u16_5) = console_core_number_conversion::wrapped::<_, u16>(point_ix);
    let Ok(point_ix_u16_6) = console_core_number_conversion::wrapped::<_, u16>(point_ix);
    let mut segment = Segment {
      dir: self.segment_dir,
      first_ix: point_ix_u16_5,
      last_ix: point_ix_u16_6,
      score: MAX_SCORE,
      ..Default::default()
    };
    self.state.min_pos = point.u;
    self.state.max_pos = point.u;
    self.state.min_coord = point.v;
    self.state.max_coord = point.v;
    self.state.min_flags = point.flags;
    self.state.max_flags = point.flags;

    let Ok(is_on_curve) = point.is_on_curve();

    match is_on_curve {
      CurvePosition::OffCurve => {
        self.state.min_on_coord = MAX_SCORE;
        self.state.max_on_coord = MIN_SCORE;
      }
      CurvePosition::OnCurve => {
        self.state.min_on_coord = point.v;
        self.state.max_on_coord = point.v;
      }
    }

    let Ok(on_edge) = self.start_on_edge(point, single, &mut segment);

    axis.segments.push(segment);
    Ok(on_edge)
  }

  fn start_on_edge(
    &mut self,
    point: &HintPoint,
    single: Flag,
    segment: &mut Segment,
  ) -> Result<Flag, Never> {
    let mut on_edge = Flag::Set;

    match single {
      Flag::Set => {
        let Ok(min_pos_i16) =
          console_core_number_conversion::wrapped::<_, i16>(self.state.min_pos);
        segment.pos = min_pos_i16;

        let Ok(point_is_on_curve) = point.is_on_curve();

        match point_is_on_curve {
          CurvePosition::OffCurve => {
            segment.flags |= TopoFlags::ROUND;
          }
          CurvePosition::OnCurve => {}
        }

        let Ok(v_i16) = console_core_number_conversion::wrapped::<_, i16>(point.v);
        segment.min_coord = v_i16;
        let Ok(v_i16_2) = console_core_number_conversion::wrapped::<_, i16>(point.v);
        segment.max_coord = v_i16_2;
        segment.height = 0;
        on_edge = Flag::Clear;
      }
      Flag::Clear => {}
    }

    Ok(on_edge)
  }

  fn finish(
    &mut self,
    axis: &mut Axis,
    points: &[HintPoint],
    point: &HintPoint,
    point_ix: u64,
  ) -> Result<(), ReadError> {
    let first_ix = self.finish_first_ix(axis)?;
    self.prev_segment_ix = self.prev_segment_ix.reject(|idx| {
      let Ok(previous) = console_core_number_conversion::index(*idx);
      !axis
        .segments
        .get(previous)
        .is_some_and(|item| first_ix == item.last_ix)
    });

    match self.prev_segment_ix {
      Some(prev_segment_ix_2) => {
        self.merge(axis, points, (point_ix, point), prev_segment_ix_2)?;
        axis.segments.pop();
      }
      None => {
        let segment = axis.segments.font_record_mut(self.segment_ix)?;
        let Ok(point_ix_u16_4) = console_core_number_conversion::wrapped::<_, u16>(point_ix);
        segment.last_ix = point_ix_u16_4;
        let Ok(()) = self.state.apply_to_segment(segment, self.flat_threshold);
        self.prev_segment_ix = Some(self.segment_ix);
        self.prev_state = self.state;
      }
    };

    Ok(())
  }

  fn finish_first_ix(&mut self, axis: &mut Axis) -> Result<u16, ReadError> {
    let Ok(position) = console_core_number_conversion::index(self.segment_ix);
    Ok(match axis.segments.get(position) {
      Some(item) => item.first_ix,
      None => return Err(ReadError::OutOfBounds),
    })
  }

  fn merge(
    &mut self,
    axis: &mut Axis,
    points: &[HintPoint],
    (point_ix, point): (u64, &HintPoint),
    prev_segment_ix_2: u64,
  ) -> Result<(), ReadError> {
    let prev_segment = axis.segments.font_record_mut(prev_segment_ix_2)?;

    let Ok(previous) = prev_segment.last_point(points);
    let previous_point = previous.ok_or(ReadError::OutOfBounds)?;

    match Equality::from(previous_point.in_dir == point.in_dir) {
      Equality::Equal => {
        self.state.min_pos = self.prev_state.min_pos.min(self.state.min_pos);
        self.state.max_pos = self.prev_state.max_pos.max(self.state.max_pos);

        let Ok(point_ix_u16) = self.point_ix_u(point_ix);
        prev_segment.last_ix = point_ix_u16;
        let Ok(()) = self
          .state
          .apply_to_segment(prev_segment, self.flat_threshold);
      }
      Equality::Unequal => {
        match UpperBound::from(
          i32::wrapping_sub(self.prev_state.max_coord, self.prev_state.min_coord).abs()
            > i32::wrapping_sub(self.state.max_coord, self.state.min_coord).abs(),
        ) {
          UpperBound::Above => {
            self.prev_state.min_pos = self.prev_state.min_pos.min(self.state.min_pos);
            self.prev_state.max_pos = self.prev_state.max_pos.max(self.state.max_pos);
            let Ok(point_ix_u16_2) = console_core_number_conversion::wrapped::<_, u16>(point_ix);
            prev_segment.last_ix = point_ix_u16_2;
            prev_segment.pos = {
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, i16>(i32::wrapping_shr(
                  i32::wrapping_add(self.prev_state.min_pos, self.prev_state.max_pos),
                  1_u32,
                ));
              migrated_value
            };
            prev_segment.delta = {
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, i16>(i32::wrapping_shr(
                  i32::wrapping_sub(self.prev_state.max_pos, self.prev_state.min_pos),
                  1_u32,
                ));
              migrated_value
            };
          }
          UpperBound::NotAbove => {
            self.state.min_pos = self.state.min_pos.min(self.prev_state.min_pos);
            self.state.max_pos = self.state.max_pos.max(self.prev_state.max_pos);
            let checked_value = axis.segments.font_record(self.segment_ix)?;
            let mut segment = *checked_value;
            let Ok(point_ix_u16_3) = console_core_number_conversion::wrapped::<_, u16>(point_ix);
            segment.last_ix = point_ix_u16_3;
            let Ok(()) = self
              .state
              .apply_to_segment(&mut segment, self.flat_threshold);
            let prior_segment_target = axis.segments.font_record_mut(prev_segment_ix_2)?;
            *prior_segment_target = segment;
            self.prev_state = self.state;
          }
        }
      }
    }

    Ok(())
  }

  fn point_ix_u(&mut self, point_ix: u64) -> Result<u16, Never> {
    match LowerBound::from(self.prev_state.min_coord < self.state.min_coord) {
      LowerBound::Below => {
        self.state.min_coord = self.prev_state.min_coord;
        self.state.min_flags = self.prev_state.min_flags;
      }
      LowerBound::NotBelow => {}
    }

    match UpperBound::from(self.prev_state.max_coord > self.state.max_coord) {
      UpperBound::Above => {
        self.state.max_coord = self.prev_state.max_coord;
        self.state.max_flags = self.prev_state.max_flags;
      }
      UpperBound::NotAbove => {}
    }

    self.state.min_on_coord = self.prev_state.min_on_coord.min(self.state.min_on_coord);
    self.state.max_on_coord = self.prev_state.max_on_coord.max(self.state.max_on_coord);
    console_core_number_conversion::wrapped::<_, u16>(point_ix)
  }
}

fn contour_start(
  points: &[HintPoint],
  contour: &Contour,
  major_dir: Direction,
) -> Result<u64, ReadError> {
  let Ok(first) = contour.first();
  let Ok(last) = contour.prev(first);
  let point = points.font_record(first)?;
  let Ok(axis) = point.out_dir.is_same_axis(major_dir);

  match axis {
    AxisComparison::Different => return Ok(first),
    AxisComparison::Same => {}
  }

  let end = points.font_record(last)?;
  let Ok(end_axis) = end.out_dir.is_same_axis(major_dir);

  match end_axis {
    AxisComparison::Different => return Ok(first),
    AxisComparison::Same => {}
  }

  let mut current = first;

  let Ok(steps) = console_core_number_conversion::fixed_index(points.len());

  for _step in 0..steps {
    let Ok(prev) = contour.prev(current);
    current = prev;
    let prior = points.font_record(current)?;
    let Ok(direction) = prior.out_dir.is_same_axis(major_dir);

    match direction {
      AxisComparison::Different => {
        let Ok(next) = contour.next(current);
        return Ok(next);
      }
      AxisComparison::Same => {}
    }

    match Equality::from(current == first) {
      Equality::Equal => break,
      Equality::Unequal => {}
    }
  }

  Ok(current)
}

#[cfg(test)]
mod tests {
  use super::{super::super::outline::Direction, *};
  use crate::MetadataProvider;
  use console_core_font_reading::{FontRef, types::GlyphId};

  #[test]
  fn horizontal_segments() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(8);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;
    let Ok(mut axis) = Axis::new(Dimension::Horizontal, outline.orientation);
    matches!(
      {
        let Ok(explicit_value) = compute_segments(&mut outline, &mut axis, ScriptGroup::Default);
        explicit_value
      },
      SegmentBuild::Complete
    );
    let Ok(()) = link_segments(&outline, &mut axis, 0, ScriptGroup::Default, None);
    let Ok(segments) = retain_segment_test_fields(&axis.segments);
    assert_eq!(segments, HORIZONTAL_SEGMENTS_EXPECTED);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn vertical_segments() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(8);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;
    let Ok(mut axis) = Axis::new(Dimension::Vertical, outline.orientation);
    matches!(
      {
        let Ok(explicit_value) = compute_segments(&mut outline, &mut axis, ScriptGroup::Default);
        explicit_value
      },
      SegmentBuild::Complete
    );
    let Ok(()) = link_segments(&outline, &mut axis, 0, ScriptGroup::Default, None);
    let Ok(segments) = retain_segment_test_fields(&axis.segments);
    assert_eq!(segments, VERTICAL_SEGMENTS_EXPECTED);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cjk_horizontal_segments() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS)?;
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(9);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;
    let Ok(mut axis) = Axis::new(Dimension::Horizontal, outline.orientation);
    matches!(
      {
        let Ok(explicit_value) = compute_segments(&mut outline, &mut axis, ScriptGroup::Cjk);
        explicit_value
      },
      SegmentBuild::Complete
    );
    let Ok(()) = link_segments(&outline, &mut axis, 67109, ScriptGroup::Cjk, None);
    let Ok(segments) = retain_segment_test_fields(&axis.segments);
    assert_eq!(segments, CJK_HORIZONTAL_SEGMENTS_EXPECTED);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cjk_vertical_segments() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS)?;
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(9);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;
    let Ok(mut axis) = Axis::new(Dimension::Vertical, outline.orientation);
    matches!(
      {
        let Ok(explicit_value) = compute_segments(&mut outline, &mut axis, ScriptGroup::Cjk);
        explicit_value
      },
      SegmentBuild::Complete
    );
    let Ok(()) = link_segments(&outline, &mut axis, 67109, ScriptGroup::Cjk, None);
    let Ok(segments) = retain_segment_test_fields(&axis.segments);
    assert_eq!(segments, CJK_VERTICAL_SEGMENTS_EXPECTED);
    ::core::result::Result::Ok(())
  }

  #[derive(Debug, PartialEq, Eq)]
  struct SegmentSnapshot {
    flags: TopoFlags,
    dir: Direction,
    pos: i16,
    delta: i16,
    min_coord: i16,
    max_coord: i16,
    height: i16,
    link_ix: Option<u16>,
    serif_ix: Option<u16>,
  }

  #[must_use]
  fn retain_segment_test_fields(
    segments: &[Segment],
  ) -> core::result::Result<Vec<SegmentSnapshot>, Never> {
    Ok(
      segments
        .iter()
        .map(|segment| SegmentSnapshot {
          flags: segment.flags,
          dir: segment.dir,
          pos: segment.pos,
          delta: segment.delta,
          min_coord: segment.min_coord,
          max_coord: segment.max_coord,
          height: segment.height,
          link_ix: segment.link_ix,
          serif_ix: segment.serif_ix,
        })
        .collect(),
    )
  }

  #[doc = " OSS Fuzz caught subtract with overflow in State::apply_to_segment."]
  #[doc = " See <https://oss-fuzz.com/testcase-detail/5446493076258816>"]
  #[doc = " and <https://issues.oss-fuzz.com/issues/438909305>"]
  #[test]
  fn state_apply_overflow() {
    let mut segment = Segment::default();
    let state = State {
      min_coord: MAX_SCORE,
      max_coord: MIN_SCORE,
      ..Default::default()
    };

    let Ok(()) = state.apply_to_segment(&mut segment, 0);
  }

  const CJK_VERTICAL_SEGMENTS_EXPECTED: [SegmentSnapshot; 10] = [
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 758,
      delta: 0,
      min_coord: 280,
      max_coord: 545,
      height: 288,
      link_ix: Some(1),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      pos: 729,
      delta: 0,
      min_coord: 288,
      max_coord: 674,
      height: 391,
      link_ix: Some(0),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      pos: 133,
      delta: 0,
      min_coord: 670,
      max_coord: 693,
      height: 34,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 757,
      delta: 0,
      min_coord: 393,
      max_coord: 458,
      height: 70,
      link_ix: None,
      serif_ix: Some(0),
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Right,
      pos: 3,
      delta: 2,
      min_coord: 727,
      max_coord: 838,
      height: 133,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 576,
      delta: 0,
      min_coord: 397,
      max_coord: 569,
      height: 177,
      link_ix: Some(7),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      pos: 547,
      delta: 0,
      min_coord: 387,
      max_coord: 569,
      height: 182,
      link_ix: None,
      serif_ix: Some(7),
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      pos: 576,
      delta: 0,
      min_coord: 536,
      max_coord: 546,
      height: 10,
      link_ix: Some(5),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      pos: -78,
      delta: 0,
      min_coord: 138,
      max_coord: 161,
      height: 34,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      pos: 788,
      delta: 0,
      min_coord: 262,
      max_coord: 294,
      height: 46,
      link_ix: None,
      serif_ix: None,
    },
  ];

  const CJK_HORIZONTAL_SEGMENTS_EXPECTED: [SegmentSnapshot; 9] = [
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 731,
      delta: 0,
      min_coord: 155,
      max_coord: 676,
      height: 524,
      link_ix: Some(1),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 670,
      delta: 0,
      min_coord: 133,
      max_coord: 712,
      height: 579,
      link_ix: Some(0),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 458,
      delta: 0,
      min_coord: 741,
      max_coord: 757,
      height: 88,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 911,
      delta: 0,
      min_coord: -9,
      max_coord: 791,
      height: 821,
      link_ix: Some(5),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 693,
      delta: 0,
      min_coord: -7,
      max_coord: 9,
      height: 18,
      link_ix: None,
      serif_ix: Some(5),
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 849,
      delta: 0,
      min_coord: 11,
      max_coord: 829,
      height: 823,
      link_ix: Some(3),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 569,
      delta: 0,
      min_coord: 547,
      max_coord: 576,
      height: 29,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 201,
      delta: 0,
      min_coord: -57,
      max_coord: 540,
      height: 599,
      link_ix: Some(8),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 138,
      delta: 0,
      min_coord: -78,
      max_coord: 543,
      height: 640,
      link_ix: Some(7),
      serif_ix: None,
    },
  ];

  const VERTICAL_SEGMENTS_EXPECTED: [SegmentSnapshot; 6] = [
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      pos: 0,
      delta: 0,
      min_coord: 85,
      max_coord: 470,
      height: 418,
      link_ix: Some(2),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 504,
      delta: 0,
      min_coord: 112,
      max_coord: 168,
      height: 56,
      link_ix: Some(3),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 109,
      delta: 0,
      min_coord: 109,
      max_coord: 427,
      height: 327,
      link_ix: Some(0),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      pos: 483,
      delta: 0,
      min_coord: 86,
      max_coord: 400,
      height: 352,
      link_ix: Some(1),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 647,
      delta: 0,
      min_coord: 76,
      max_coord: 103,
      height: 29,
      link_ix: None,
      serif_ix: Some(1),
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      pos: 592,
      delta: 0,
      min_coord: 131,
      max_coord: 437,
      height: 346,
      link_ix: None,
      serif_ix: Some(1),
    },
  ];

  const HORIZONTAL_SEGMENTS_EXPECTED: [SegmentSnapshot; 8] = [
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 55,
      delta: 0,
      min_coord: 26,
      max_coord: 360,
      height: 372,
      link_ix: Some(3),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 112,
      delta: 0,
      min_coord: 481,
      max_coord: 504,
      height: 34,
      link_ix: Some(2),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 168,
      delta: 0,
      min_coord: 483,
      max_coord: 504,
      height: 26,
      link_ix: Some(1),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 109,
      delta: 0,
      min_coord: 109,
      max_coord: 366,
      height: 288,
      link_ix: Some(0),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      pos: 453,
      delta: 0,
      min_coord: 169,
      max_coord: 432,
      height: 304,
      link_ix: Some(7),
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Up,
      pos: 62,
      delta: 0,
      min_coord: 517,
      max_coord: 566,
      height: 76,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::ROUND,
      dir: Direction::Down,
      pos: 103,
      delta: 0,
      min_coord: 619,
      max_coord: 647,
      height: 41,
      link_ix: None,
      serif_ix: None,
    },
    SegmentSnapshot {
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      pos: 507,
      delta: 0,
      min_coord: 40,
      max_coord: 485,
      height: 498,
      link_ix: Some(4),
      serif_ix: None,
    },
  ];
}
