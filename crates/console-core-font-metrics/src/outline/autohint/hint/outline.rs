//! Apply edge hints to an outline.
//!
//! This happens in three passes:
//! 1. Align points that are directly attached to edges. These are the points
//!    which originally generated the edge and are coincident with the edge
//!    coordinate (within a threshold) for a given axis. This may include
//!    points that were originally classified as weak.
//! 2. Interpolate non-weak points that were not touched by the previous pass.
//!    This searches for the edges that enclose the point and interpolates the
//!    coordinate based on the adjustment applied to those edges.
//! 3. Interpolate remaining untouched points. These are generally the weak
//!    points: those that are very near other points or lacking a dominant
//!    inward or outward direction.
//!
//! The final result is a fully hinted outline.

use crate::explicit_answers::{Maximum, Membership, Minimum, Requirements, UpperBound};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::super::{
  ScaleFlags,
  metrics::{Scale, fixed_div, fixed_mul},
  outline::{HintPoint, Outline},
  recorder::HintsRecorder,
  style::ScriptGroup,
  topo::{Axis, Dimension},
};
use console_core_font_reading::tables::glyf::PointMarker;
use core::cmp::Ordering;

#[doc = " Align all points of an edge to the same coordinate value."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1324>"]
pub(crate) fn align_edge_points(
  outline: &mut Outline,
  axis: &Axis,
  group: ScriptGroup,
  scale: &Scale,
) -> Result<Option<()>, Never> {
  let edges = axis.edges.as_slice();
  let segments = axis.segments.as_slice();
  let points = outline.points.as_mut_slice();

  let snap = match group {
    ScriptGroup::Default => Membership::Included,
    ScriptGroup::Cjk | ScriptGroup::Indic => {
      let flag = match axis.dim {
        Dimension::Horizontal => ScaleFlags::HORIZONTAL_SNAP,
        Dimension::Vertical => ScaleFlags::VERTICAL_SNAP,
      };
      let Ok(enabled) = scale.flags.contains(flag);
      enabled
    }
  };

  for segment in segments {
    let edge = {
      let Ok(explicit_value) = segment.edge(edges);

      match explicit_value {
        Some(edge) => edge,
        None => continue,
      }
    };
    let delta = i32::wrapping_sub(edge.pos, edge.opos);
    let Ok(mut point_ix) = segment.first();
    let last_ix = {
      let Ok(explicit_value) = segment.last();
      explicit_value
    };

    let Ok(contour_steps) = console_core_number_conversion::fixed_index(points.len());

    'inner_loop_2: for _step in 0..contour_steps {
      let point = match points.font_record_mut(point_ix) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };

      let (coordinate, marker) = match axis.dim {
        Dimension::Horizontal => (&mut point.x, PointMarker::TOUCHED_X),
        Dimension::Vertical => (&mut point.y, PointMarker::TOUCHED_Y),
      };
      *coordinate = match snap {
        Membership::Included => edge.pos,
        Membership::Excluded => coordinate.wrapping_add(delta),
      };
      let Ok(()) = point.flags.set_marker(marker);

      match Equality::from(point_ix == last_ix) {
        Equality::Equal => break 'inner_loop_2,
        Equality::Unequal => {}
      }

      let Ok(point_item) = point.next();
      point_ix = point_item;
    }
  }

  Ok(Some(()))
}

#[doc = " Align the strong points; equivalent to the TrueType `IP` instruction."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1399>"]
pub(crate) fn align_strong_points(
  outline: &mut Outline,
  axis: &mut Axis,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<Option<()>, Never> {
  match crate::explicit_answers::Emptiness::from(axis.edges.is_empty()) {
    crate::explicit_answers::Emptiness::Empty => {
      return Ok(Some(()));
    }
    crate::explicit_answers::Emptiness::NonEmpty => {}
  }

  let dim = axis.dim;
  let Ok(touch_flag) = align_strong_points_touch_flag(dim);
  let points = outline.points.as_mut_slice();

  for (point_ix, point) in points.iter_mut().enumerate() {
    match point
      .flags
      .marker_presence(touch_flag | PointMarker::WEAK_INTERPOLATION)
    {
      Ok(console_core_font_reading::Presence::Present) => continue,
      Ok(console_core_font_reading::Presence::Absent) => {}
    }

    let Ok((u, ou)) = align_strong_point(dim, point);
    let edges = axis.edges.as_mut_slice();

    let edge = match edges.first() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let delta = i32::wrapping_sub(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
        migrated_value
      },
      u,
    );

    match Minimum::from(delta >= 0) {
      Minimum::Reached => {
        match recorder.as_mut() {
          Some(recorder_2) => {
            let Ok(index) = console_core_number_conversion::fixed_index(point_ix);
            let Ok(()) = recorder_2.record_ip_before(dim, index);
          }
          None => {}
        }

        let Ok(()) = store_point(
          point,
          dim,
          i32::wrapping_sub(edge.pos, i32::wrapping_sub(edge.opos, ou)),
        );
        continue;
      }
      Minimum::NotReached => {}
    }

    let edge_2 = match edges.last() {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let delta_2 = i32::wrapping_sub(u, {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, i32>(edge_2.fpos);
      migrated_value
    });

    match Minimum::from(delta_2 >= 0) {
      Minimum::Reached => {
        match recorder.as_mut() {
          Some(recorder_3) => {
            let Ok(index) = console_core_number_conversion::fixed_index(point_ix);
            let Ok(()) = recorder_3.record_ip_after(dim, index);
          }
          None => {}
        }

        let Ok(()) = store_point(
          point,
          dim,
          i32::wrapping_add(edge_2.pos, i32::wrapping_sub(ou, edge_2.opos)),
        );
        continue;
      }
      Minimum::NotReached => {}
    }

    let min_ix = match edge_at_or_after(edges, u) {
      Ok(ix) => ix,
      Err(_out_of_bounds) => return Ok(None),
    };
    let nearest = match edges.font_record(min_ix) {
      Ok(value) => value,
      Err(_out_of_bounds) => return Ok(None),
    };

    match Equality::from(i32::from(nearest.fpos) == u) {
      Equality::Equal => {
        match recorder.as_mut() {
          Some(active) => {
            let Ok(index) = console_core_number_conversion::fixed_index(point_ix);
            let Ok(()) = active.record_ip_on(
              dim,
              crate::arguments::EdgeReference {
                point_ix: index,
                edge_ix: min_ix,
              },
            );
          }
          None => {}
        }

        let Ok(()) = store_point(point, dim, nearest.pos);
        continue;
      }
      Equality::Unequal => {}
    }

    let before_ix = match min_ix.checked_sub(1) {
      Some(previous) => previous,
      None => continue,
    };
    let edge_before = match edges.font_record(before_ix) {
      Ok(explicit_value) => explicit_value,
      Err(_out_of_bounds) => return Ok(None),
    };
    let before_pos = edge_before.pos;
    let Ok(before_fpos) = console_core_number_conversion::wrapped::<_, i32>(edge_before.fpos);
    let scale = match edge_before.scale {
      0 => {
        let edge_after = match edges.font_record(min_ix) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        };
        let Ok(fpos_i32_3) = console_core_number_conversion::wrapped::<_, i32>(edge_after.fpos);
        let Ok(scale) = fixed_div(crate::arguments::FixedQuotient {
          numerator: i32::wrapping_sub(edge_after.pos, edge_before.pos),
          denominator: i32::wrapping_sub(fpos_i32_3, before_fpos),
        });
        match edges.font_record_mut(before_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .scale = scale;
        scale
      }
      _ => edge_before.scale,
    };

    match recorder.as_mut() {
      Some(recorder_6) => {
        let Ok(point_ix_count_3) = console_core_number_conversion::fixed_index(point_ix);
        let Ok(()) = recorder_6.record_ip_between(
          dim,
          crate::arguments::EdgeInterval {
            point_ix: point_ix_count_3,
            before_edge_ix: before_ix,
            after_edge_ix: min_ix,
          },
        );
      }
      None => {}
    }

    let Ok(()) = store_point(
      point,
      dim,
      i32::wrapping_add(before_pos, {
        let Ok(explicit_value) = fixed_mul(i32::wrapping_sub(u, before_fpos), scale);
        explicit_value
      }),
    );
  }

  Ok(Some(()))
}

fn align_strong_points_touch_flag(dim: Dimension) -> Result<PointMarker, Never> {
  Ok(match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => PointMarker::TOUCHED_X,
    Equality::Unequal => PointMarker::TOUCHED_Y,
  })
}

fn align_strong_point(dim: Dimension, point: &mut HintPoint) -> Result<(i32, i32), Never> {
  Ok(match Equality::from(dim == Dimension::Vertical) {
    Equality::Equal => (point.fy, point.oy),
    Equality::Unequal => (point.fx, point.ox),
  })
}

#[doc = " Align the weak points; equivalent to the TrueType `IUP` instruction."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1673>"]
pub(crate) fn align_weak_points(
  outline: &mut Outline,
  dim: Dimension,
) -> Result<Option<()>, Never> {
  let Ok(touch_marker) = align_weak_points_touch_marker(outline, dim);

  for contour in &outline.contours {
    let Ok(contour_range) = contour.range();
    let Ok(indices) = console_core_number_conversion::indices(contour_range);
    let points = match outline.points.get_mut(indices) {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    let first_touched_ix = match points.iter().position(|point| {
      matches!(
        {
          let Ok(parsed) = point.flags.marker_presence(touch_marker);
          parsed
        },
        console_core_font_reading::Presence::Present
      )
    }) {
      Some(first) => {
        let Ok(position) = console_core_number_conversion::fixed_index(first);
        position
      }
      None => continue,
    };
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(points.len());
    let last_ix = fixed_index.wrapping_sub(1);
    let mut point_ix = first_touched_ix;
    let mut last_touched_ix = first_touched_ix;

    'outer: for _step in first_touched_ix..=last_ix {
      let point_ix_steps = point_ix..last_ix;

      'over__point_ix_step_3: for _point_ix_step in point_ix_steps {
        let Ok(next) = console_core_number_conversion::index(point_ix.wrapping_add(1));
        let following = match points.get(next) {
          Some(point) => point,
          None => return Ok(None),
        };

        match following.flags.marker_presence(touch_marker) {
          Ok(console_core_font_reading::Presence::Present) => {}
          Ok(console_core_font_reading::Presence::Absent) => break 'over__point_ix_step_3,
        }

        point_ix = u64::wrapping_add(point_ix, 1);
      }

      last_touched_ix = point_ix;

      point_ix = u64::wrapping_add(point_ix, 1);

      'inner_loop_3: for _step in last_touched_ix..=last_ix {
        match UpperBound::from(point_ix > last_ix) {
          UpperBound::Above => break 'outer,
          UpperBound::NotAbove => {}
        }

        match match points.font_record(point_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        }
        .flags
        .marker_presence(touch_marker)
        {
          Ok(console_core_font_reading::Presence::Present) => break 'inner_loop_3,
          Ok(console_core_font_reading::Presence::Absent) => {}
        }

        point_ix = u64::wrapping_add(point_ix, 1);
      }

      let Ok(_interpolation) = iup_interpolate(
        points,
        crate::arguments::PointInterpolation {
          p1_ix: u64::wrapping_add(last_touched_ix, 1),
          p2_ix: u64::wrapping_sub(point_ix, 1),
          ref1_ix: last_touched_ix,
          ref2_ix: point_ix,
        },
      );
    }

    match Equality::from(last_touched_ix == first_touched_ix) {
      Equality::Equal => {
        let Ok(_interpolation) = iup_shift(
          points,
          crate::arguments::PointShift {
            p1_ix: 0,
            p2_ix: last_ix,
            ref_ix: first_touched_ix,
          },
        );
      }
      Equality::Unequal => {
        match crate::explicit_answers::LowerBound::from(last_touched_ix < last_ix) {
          crate::explicit_answers::LowerBound::Below => {
            let Ok(_interpolation) = iup_interpolate(
              points,
              crate::arguments::PointInterpolation {
                p1_ix: u64::wrapping_add(last_touched_ix, 1),
                p2_ix: last_ix,
                ref1_ix: last_touched_ix,
                ref2_ix: first_touched_ix,
              },
            );
          }
          crate::explicit_answers::LowerBound::NotBelow => {}
        }

        match UpperBound::from(first_touched_ix > 0) {
          UpperBound::Above => {
            let Ok(_interpolation) = iup_interpolate(
              points,
              crate::arguments::PointInterpolation {
                p1_ix: 0,
                p2_ix: u64::wrapping_sub(first_touched_ix, 1),
                ref1_ix: last_touched_ix,
                ref2_ix: first_touched_ix,
              },
            );
          }
          UpperBound::NotAbove => {}
        }
      }
    }
  }

  align_weak_points_dim(outline, dim)
}

fn align_weak_points_touch_marker(
  outline: &mut Outline,
  dim: Dimension,
) -> Result<PointMarker, Never> {
  Ok(match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      for point in &mut outline.points {
        point.u = point.x;
        point.v = point.ox;
      }

      PointMarker::TOUCHED_X
    }
    Equality::Unequal => {
      for point in &mut outline.points {
        point.u = point.y;
        point.v = point.oy;
      }

      PointMarker::TOUCHED_Y
    }
  })
}

fn align_weak_points_dim(outline: &mut Outline, dim: Dimension) -> Result<Option<()>, Never> {
  match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      for point in &mut outline.points {
        point.x = point.u;
      }
    }
    Equality::Unequal => {
      for point in &mut outline.points {
        point.y = point.u;
      }
    }
  }

  Ok(Some(()))
}

#[inline(always)]
fn store_point(point: &mut HintPoint, dim: Dimension, u: i32) -> Result<(), Never> {
  match Equality::from(dim == Dimension::Horizontal) {
    Equality::Equal => {
      point.x = u;
      let Ok(()) = point.flags.set_marker(PointMarker::TOUCHED_X);
    }
    Equality::Unequal => {
      point.y = u;
      let Ok(()) = point.flags.set_marker(PointMarker::TOUCHED_Y);
    }
  };

  Ok(())
}

#[doc = " Shift original coordinates of all points between `p1_ix` and `p2_ix`"]
#[doc = " (inclusive) to get hinted coordinates using the same difference as"]
#[doc = " given by the point at `ref_ix`."]
#[doc = ""]
#[doc = " The `u` and `v` members are the current and original coordinate values,"]
#[doc = " respectively."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1578>"]
fn iup_shift(
  points: &mut [HintPoint],
  crate::arguments::PointShift {
    p1_ix,
    p2_ix,
    ref_ix,
  }: crate::arguments::PointShift,
) -> Result<Option<()>, Never> {
  let ref_point = match points.font_record(ref_ix) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let delta = i32::wrapping_sub(ref_point.u, ref_point.v);

  match delta {
    0 => {
      return Ok(Some(()));
    }
    _ => {}
  }

  let Ok(indices) = console_core_number_conversion::indices(p1_ix..ref_ix);

  for point in match points.get_mut(indices) {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  } {
    point.u = i32::wrapping_add(point.v, delta);
  }

  let Ok(indices_inclusive) =
    console_core_number_conversion::indices_inclusive(ref_ix.wrapping_add(1)..=p2_ix);

  for point in match points.get_mut(indices_inclusive) {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  } {
    point.u = i32::wrapping_add(point.v, delta);
  }

  Ok(Some(()))
}

#[doc = " Interpolate the original coordinates all of points between `p1_ix` and"]
#[doc = " `p2_ix` (inclusive) to get hinted coordinates, using the points at"]
#[doc = " `ref1_ix` and `ref2_ix` as the reference points."]
#[doc = ""]
#[doc = " The `u` and `v` members are the current and original coordinate values,"]
#[doc = " respectively."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L1605>"]
fn iup_interpolate(
  points: &mut [HintPoint],
  crate::arguments::PointInterpolation {
    p1_ix,
    p2_ix,
    ref1_ix,
    ref2_ix,
  }: crate::arguments::PointInterpolation,
) -> Result<Option<()>, Never> {
  match ::core::cmp::Ord::cmp(
    &::core::convert::identity(p1_ix),
    &::core::convert::identity(p2_ix),
  ) {
    ::core::cmp::Ordering::Greater => {
      return Ok(Some(()));
    }
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
  }

  let mut ref_point1 = match points.font_record(ref1_ix) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };
  let mut ref_point2 = match points.font_record(ref2_ix) {
    Ok(explicit_value) => explicit_value,
    Err(_out_of_bounds) => return Ok(None),
  };

  match UpperBound::from(ref_point1.v > ref_point2.v) {
    UpperBound::Above => {
      core::mem::swap(&mut ref_point1, &mut ref_point2);
    }
    UpperBound::NotAbove => {}
  }

  let (u1, v1) = (ref_point1.u, ref_point1.v);
  let (u2, v2) = (ref_point2.u, ref_point2.v);
  let d1 = i32::wrapping_sub(u1, v1);
  let d2 = i32::wrapping_sub(u2, v2);

  match (u1 == u2, v1 == v2) {
    (true, _) | (_, true) => {
      let Ok(indices_inclusive) =
        console_core_number_conversion::indices_inclusive(p1_ix..=p2_ix);

      for point in match points.get_mut(indices_inclusive) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        point.u = match Maximum::from(point.v <= v1) {
          Maximum::Within => i32::wrapping_add(point.v, d1),
          Maximum::Outside => match Minimum::from(point.v >= v2) {
            Minimum::Reached => i32::wrapping_add(point.v, d2),
            Minimum::NotReached => u1,
          },
        };
      }
    }
    (false, false) => {
      let Ok(scale) = fixed_div(crate::arguments::FixedQuotient {
        numerator: i32::wrapping_sub(u2, u1),
        denominator: i32::wrapping_sub(v2, v1),
      });

      let Ok(indices_inclusive) =
        console_core_number_conversion::indices_inclusive(p1_ix..=p2_ix);

      for point in match points.get_mut(indices_inclusive) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      } {
        let Ok(interpolated) = fixed_mul(i32::wrapping_sub(point.v, v1), scale);
        point.u = match Maximum::from(point.v <= v1) {
          Maximum::Within => i32::wrapping_add(point.v, d1),
          Maximum::Outside => match Minimum::from(point.v >= v2) {
            Minimum::Reached => i32::wrapping_add(point.v, d2),
            Minimum::NotReached => i32::wrapping_add(u1, interpolated),
          },
        };
      }
    }
  }

  Ok(Some(()))
}

fn edge_at_or_after(
  edges: &[super::super::topo::Edge],
  u: i32,
) -> Result<u64, console_core_font_reading::ReadError> {
  let Ok(mut high) = console_core_number_conversion::fixed_index(edges.len());

  match Maximum::from(high <= 8) {
    Maximum::Within => {
      for (position, edge) in (0_u64..).zip(edges) {
        match crate::explicit_answers::Minimum::from(i32::from(edge.fpos) >= u) {
          crate::explicit_answers::Minimum::Reached => return Ok(position),
          crate::explicit_answers::Minimum::NotReached => {}
        }
      }

      return Ok(0);
    }
    Maximum::Outside => {}
  }

  let mut low = 0_u64;
  let steps = 0..high;

  for _step in steps {
    match Requirements::from(low < high) {
      Requirements::Unmet => break,
      Requirements::Met => {}
    }

    let mid = low.midpoint(high);
    let edge = edges.font_record(mid)?;

    match u.cmp(&i32::from(edge.fpos)) {
      Ordering::Less => high = mid,
      Ordering::Greater => low = mid.wrapping_add(1),
      Ordering::Equal => return Ok(mid),
    }
  }

  Ok(low)
}

#[cfg(test)]
mod tests {
  use super::{
    super::super::{
      metrics::{Scale, compute_unscaled_style_metrics},
      recorder::{EdgeAction, HintAction, HintsRecorder, PointAction},
      shape::{Shaper, ShaperMode},
      style,
    },
    super::{EdgeMetrics, HintedMetrics},
    *,
  };
  use crate::{MetadataProvider, attribute::Style};
  use console_core_font_reading::{
    FontRef, TableProvider,
    types::{F2Dot14, GlyphId},
  };

  #[test]
  fn hinted_coords_and_metrics_default() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let (outline, metrics) = {
      hint_outline(
        &font,
        crate::instance::PixelsPerEm(16.0),
        Default::default(),
        {
          let Ok(value) = GlyphId::new(9);
          value
        },
        style::StyleClass::HEBR,
      )?
    };

    #[rustfmt::skip]
        let expected_coords = [
            (133, -256),
            (133, 282),
            (133, 343),
            (146, 431),
            (158, 463),
            (158, 463),
            (57, 463),
            (30, 463),
            (0, 495),
            (0, 534),
            (0, 548),
            (2, 570),
            (11, 604),
            (17, 633),
            (50, 633),
            (50, 629),
            (50, 604),
            (77, 576),
            (101, 576),
            (163, 576),
            (180, 576),
            (192, 562),
            (192, 542),
            (192, 475),
            (190, 457),
            (187, 423),
            (187, 366),
            (187, 315),
            (187, -220),
            (178, -231),
            (159, -248),
            (146, -256),
        ];
    let coords = outline
      .points
      .iter()
      .map(|point| (point.x, point.y))
      .collect::<Vec<_>>();
    assert_eq!(coords, expected_coords);
    let expected_metrics = HintedMetrics {
      x_scale: 67109,
      edge_metrics: Some(EdgeMetrics {
        left_opos: 15,
        left_pos: 0,
        right_opos: 210,
        right_pos: 192,
      }),
    };
    assert_eq!(metrics, expected_metrics);
    Ok(())
  }

  #[test]
  fn recorder_collects_edge_and_point_actions() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(9);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;
    let Ok(metrics) =
      compute_unscaled_style_metrics(&shaper, &[], style::StyleClass::HEBR, Default::default());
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
      ({
        let Ok(explicit_value) = metrics.style_class();
        explicit_value
      })
      .script
      .group,
    );
    let mut recorder = HintsRecorder::default();

    let Ok(_plan) = super::super::hint_outline_with_recorder(
      &mut outline,
      &metrics,
      &scale,
      None,
      &mut recorder,
    );

    assert!(
      recorder
        .actions
        .iter()
        .any(|record| matches!(record, HintAction::Edge(edge) if edge.blue.is_some()))
    );
    assert!(recorder.actions.iter().any(|record| {
            matches!(
                record,
                HintAction::Edge(edge)
                    if matches!(edge.action, EdgeAction::Blue | EdgeAction::BlueAnchor | EdgeAction::Anchor | EdgeAction::Stem | EdgeAction::Adjust)
            )
        }));
    assert!(recorder.actions.iter().any(|record| {
            matches!(
                record,
                HintAction::Point(point)
                    if matches!(point.action, PointAction::IpBefore | PointAction::IpAfter | PointAction::IpOn | PointAction::IpBetween)
            )
        }));
    Ok(())
  }

  #[test]
  fn hinted_coords_and_metrics_cjk() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS)?;
    let (outline, metrics) = {
      hint_outline(
        &font,
        crate::instance::PixelsPerEm(16.0),
        Default::default(),
        {
          let Ok(value) = GlyphId::new(9);
          value
        },
        style::StyleClass::HANI,
      )?
    };

    let expected_coords = HINTED_COORDS_AND_METRICS_CJK_EXPECTED_COORDS;
    let coords = outline
      .points
      .iter()
      .map(|point| (point.x, point.y))
      .collect::<Vec<_>>();
    assert_eq!(coords, expected_coords);
    let expected_metrics = HintedMetrics {
      x_scale: 67109,
      edge_metrics: Some(EdgeMetrics {
        left_opos: 141,
        left_pos: 128,
        right_opos: 933,
        right_pos: 896,
      }),
    };
    assert_eq!(metrics, expected_metrics);
    Ok(())
  }

  #[doc = " Empty glyphs (like spaces) have no edges and therefore no edge"]
  #[doc = " metrics"]
  #[test]
  fn missing_edge_metrics() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CUBIC_GLYF)?;
    let (_outline, metrics) = {
      hint_outline(
        &font,
        crate::instance::PixelsPerEm(16.0),
        Default::default(),
        {
          let Ok(value) = GlyphId::new(1);
          value
        },
        style::StyleClass::LATN,
      )?
    };
    let expected_metrics = HintedMetrics {
      x_scale: 65536,
      edge_metrics: None,
    };
    assert_eq!(metrics, expected_metrics);
    Ok(())
  }

  #[test]
  fn skia_ahem_test_case() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::AHEM)?;
    let outline = ({
      hint_outline(
        &font,
        crate::instance::PixelsPerEm(24.0),
        Default::default(),
        {
          let Ok(value) = GlyphId::new(5);
          value
        },
        style::StyleClass::LATN,
      )?
    })
    .0;
    let expected_coords = [(0, 1216), (1536, 1216), (1536, -320), (0, -320)];

    let expected_float_coords = [(0.0, 19.0), (24.0, 19.0), (24.0, -5.0), (0.0, -5.0)];
    let coords = outline
      .points
      .iter()
      .map(|point| (point.x, point.y))
      .collect::<Vec<_>>();
    let float_coords = coords
      .iter()
      .map(|(x, y)| {
        (
          ({
            let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
              <i64 as ::core::convert::From<i32>>::from(*x),
            );
            _converted_number
          }) / 64.0,
          ({
            let Ok(_converted_number) = ::console_core_number_conversion::nearest_f32_from_i64(
              <i64 as ::core::convert::From<i32>>::from(*y),
            );
            _converted_number
          }) / 64.0,
        )
      })
      .collect::<Vec<_>>();
    assert_eq!(coords, expected_coords);
    assert_eq!(float_coords, expected_float_coords);
    Ok(())
  }

  fn hint_outline(
    font: &FontRef,
    size: crate::instance::PixelsPerEm,
    coords: &[F2Dot14],
    gid: GlyphId,
    style: &style::StyleClass,
  ) -> Result<(Outline, HintedMetrics), crate::outline::error::DrawError> {
    let Ok(shaper) = Shaper::new(font, ShaperMode::Nominal);
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture glyph",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, coords, Default::default())?;
    let Ok(metrics) = compute_unscaled_style_metrics(&shaper, coords, style, Default::default());
    let Ok(scale) = Scale::new(
      size,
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
      ({
        let Ok(explicit_value) = metrics.style_class();
        explicit_value
      })
      .script
      .group,
    );
    let Ok(hinted_metrics) = super::super::hint_outline(&mut outline, &metrics, &scale, None);

    Ok((outline, hinted_metrics))
  }

  const HINTED_COORDS_AND_METRICS_CJK_EXPECTED_COORDS: [(i32, i32); 114] = [
    (279, 768),
    (568, 768),
    (618, 829),
    (618, 829),
    (634, 812),
    (657, 788),
    (685, 758),
    (695, 746),
    (692, 720),
    (667, 720),
    (288, 720),
    (704, 704),
    (786, 694),
    (785, 685),
    (777, 672),
    (767, 670),
    (767, 163),
    (767, 159),
    (750, 148),
    (728, 142),
    (716, 142),
    (704, 142),
    (402, 767),
    (473, 767),
    (473, 740),
    (450, 598),
    (338, 357),
    (236, 258),
    (220, 270),
    (274, 340),
    (345, 499),
    (390, 675),
    (344, 440),
    (398, 425),
    (464, 384),
    (496, 343),
    (501, 307),
    (486, 284),
    (458, 281),
    (441, 291),
    (434, 314),
    (398, 366),
    (354, 416),
    (334, 433),
    (832, 841),
    (934, 830),
    (932, 819),
    (914, 804),
    (896, 802),
    (896, 30),
    (896, 5),
    (885, -35),
    (848, -60),
    (809, -65),
    (807, -51),
    (794, -27),
    (781, -19),
    (767, -11),
    (715, 0),
    (673, 5),
    (673, 21),
    (673, 21),
    (707, 18),
    (756, 15),
    (799, 13),
    (807, 13),
    (821, 13),
    (832, 23),
    (832, 35),
    (407, 624),
    (594, 624),
    (594, 546),
    (396, 546),
    (569, 576),
    (558, 576),
    (599, 614),
    (677, 559),
    (671, 552),
    (654, 547),
    (636, 545),
    (622, 458),
    (572, 288),
    (488, 130),
    (357, -5),
    (259, -60),
    (246, -45),
    (327, 9),
    (440, 150),
    (516, 311),
    (558, 486),
    (128, 542),
    (158, 581),
    (226, 576),
    (223, 562),
    (207, 543),
    (193, 539),
    (193, -44),
    (193, -46),
    (175, -56),
    (152, -64),
    (141, -64),
    (128, -64),
    (195, 850),
    (300, 820),
    (295, 799),
    (259, 799),
    (234, 712),
    (163, 543),
    (80, 395),
    (33, 338),
    (19, 347),
    (54, 410),
    (120, 575),
    (176, 759),
  ];
}
