//! Edge detection.
//!
//! Edges are sets of segments that all lie within a threshold based on
//! stem widths.
//!
//! Here we compute edges from the segment list, assign properties (round,
//! serif, links) and then associate them with blue zones.

use crate::explicit_answers::{
  Flag, HintDirection, LowerBound, Minimum, Requirements, UpperBound,
};
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use super::{
  super::{
    metrics::{Scale, ScaledAxisMetrics, ScaledBlue, UnscaledBlue, fixed_div, fixed_mul},
    outline::Direction,
    style::ScriptGroup,
  },
  Axis, BlueProvenance, Dimension, Edge, TopoFlags,
};

#[doc = " Links segments to edges, using feature analysis for selection."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2128>"]
pub(crate) fn compute_edges(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  hint_direction: HintDirection,
  y_scale: i32,
  group: ScriptGroup,
) -> Result<(), Never> {
  axis.edges.clear();
  let scale = metrics.scale;

  let Ok((order, segment_length_threshold)) =
    compute_edges_order(axis, hint_direction, y_scale, group);

  let Ok(segment_width_threshold) = fixed_div(crate::arguments::FixedQuotient {
    numerator: 32,
    denominator: scale,
  });

  let initial_threshold = metrics.width_metrics.edge_distance_threshold;
  const EDGE_DISTANCE_THRESHOLD_MAX: i32 = 64 / 4;
  let edge_distance_threshold = match Equality::from(group == ScriptGroup::Default) {
    Equality::Equal => {
      let Ok(fixed_mul_2) = fixed_mul(initial_threshold, scale);
      let Ok(explicit_value) = fixed_div(crate::arguments::FixedQuotient {
        numerator: fixed_mul_2.min(EDGE_DISTANCE_THRESHOLD_MAX),
        denominator: scale,
      });
      explicit_value
    }
    Equality::Unequal => {
      let Ok(threshold) = fixed_mul(initial_threshold, scale);

      match UpperBound::from(threshold > EDGE_DISTANCE_THRESHOLD_MAX) {
        UpperBound::Above => {
          let Ok(explicit_value) = fixed_div(crate::arguments::FixedQuotient {
            numerator: EDGE_DISTANCE_THRESHOLD_MAX,
            denominator: scale,
          });
          explicit_value
        }
        UpperBound::NotAbove => initial_threshold,
      }
    }
  };

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.segments.len());

  for segment_ix in 0..fixed_index {
    let segment = match axis.segments.font_record(segment_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    match Equality::from(group == ScriptGroup::Default) {
      Equality::Equal => {
        let Ok(height_i32) = console_core_number_conversion::wrapped::<_, i32>(segment.height);

        let Ok(delta) = console_core_number_conversion::wrapped::<_, i32>(segment.delta);

        match (
          height_i32 < segment_length_threshold,
          delta > segment_width_threshold,
          segment.dir,
        ) {
          (true, ..) | (_, true, _) | (_, _, Direction::None) => continue,
          _ => {}
        }

        let short = height_i32.wrapping_mul(2) < segment_length_threshold.wrapping_mul(3);

        match (segment.serif_ix, short) {
          (Some(_), true) => continue,
          _ => {}
        }
      }
      Equality::Unequal => {}
    }

    let mut best_dist = i32::MAX;
    let mut best_edge_ix = None;

    let Ok(edge_ix_limit) = console_core_number_conversion::fixed_index(axis.edges.len());

    'over_edge_ix_2: for edge_ix in 0..edge_ix_limit {
      let edge = match axis.edges.font_record(edge_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let Ok(pos_i32) = console_core_number_conversion::wrapped::<_, i32>(segment.pos);
      let Ok(fpos_i32) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
      let dist = i32::wrapping_sub(pos_i32, fpos_i32).abs();

      match (
        dist < edge_distance_threshold.min(best_dist),
        edge.dir == segment.dir,
      ) {
        (true, true) => {}
        _ => continue 'over_edge_ix_2,
      }

      match Equality::from(group == ScriptGroup::Default) {
        Equality::Equal => {
          best_edge_ix = Some(edge_ix);
          break 'over_edge_ix_2;
        }
        Equality::Unequal => {}
      }

      let Ok(segment_link) = segment.link(&axis.segments);

      let separation = match segment_link.copied() {
        Some(link) => match link_distance(axis, edge, &link, edge_distance_threshold) {
          Ok(distance) => Minimum::from(distance >= edge_distance_threshold),
          Err(_out_of_bounds) => return Ok(()),
        },
        None => Minimum::NotReached,
      };

      match separation {
        Minimum::Reached => continue 'over_edge_ix_2,
        Minimum::NotReached => {}
      }

      best_dist = dist;
      best_edge_ix = Some(edge_ix);
    }

    match best_edge_ix {
      Some(edge_ix) => {
        let Ok(()) = axis.append_segment_to_edge(crate::arguments::SegmentLink {
          segment_ix,
          edge_ix,
        });
      }
      None => {
        let Ok(pos_i32_4) = console_core_number_conversion::wrapped::<_, i32>(segment.pos);
        let Ok(opos) = fixed_mul(pos_i32_4, scale);
        let Ok(segment_ix_u16) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
        let Ok(segment_ix_u16_2) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
        let edge = Edge {
          fpos: segment.pos,
          opos,
          pos: opos,
          dir: segment.dir,
          first_ix: segment_ix_u16,
          last_ix: segment_ix_u16_2,
          ..Default::default()
        };
        let Ok(()) = axis.insert_edge(edge, order);
        let Ok(segment_ix_u16_3) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
        match axis.segments.font_record_mut(segment_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        }
        .edge_next_ix = Some(segment_ix_u16_3);
      }
    }
  }

  match Equality::from(group == ScriptGroup::Default) {
    Equality::Equal => {
      let Ok(segment_ix_limit) = console_core_number_conversion::fixed_index(axis.segments.len());

      for segment_ix in 0..segment_ix_limit {
        let segment = match axis.segments.font_record(segment_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };

        match Equality::from(segment.dir == Direction::None) {
          Equality::Unequal => continue,
          Equality::Equal => {}
        }

        match axis
          .edges
          .iter()
          .enumerate()
          .flat_map(|(ix, edge)| {
            let Ok(pos_i32_5) = console_core_number_conversion::wrapped::<_, i32>(segment.pos);
            let Ok(fpos_i32_2) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
            (i32::wrapping_sub(pos_i32_5, fpos_i32_2).abs() < edge_distance_threshold)
              .then_some(ix)
          })
          .next()
        {
          Some(edge_ix) => {
            let Ok(edge_ix_count) = console_core_number_conversion::fixed_index(edge_ix);
            let Ok(()) = axis.append_segment_to_edge(crate::arguments::SegmentLink {
              segment_ix,
              edge_ix: edge_ix_count,
            });
          }
          None => {}
        }
      }
    }
    Equality::Unequal => {}
  }

  let Ok(()) = link_segments_to_edges(axis);
  let Ok(()) = compute_edge_properties(axis);

  Ok(())
}

fn compute_edges_order(
  axis: &mut Axis,
  hint_direction: HintDirection,
  y_scale: i32,
  group: ScriptGroup,
) -> Result<(HintDirection, i32), Never> {
  let order = match (axis.dim, group) {
    (Dimension::Vertical, ScriptGroup::Default) => hint_direction,
    _ => HintDirection::Ascending,
  };

  let segment_length_threshold = match Equality::from(axis.dim == Dimension::Horizontal) {
    Equality::Equal => {
      let Ok(explicit_value) = fixed_div(crate::arguments::FixedQuotient {
        numerator: 64,
        denominator: y_scale,
      });
      explicit_value
    }
    Equality::Unequal => 0,
  };
  Ok((order, segment_length_threshold))
}

#[doc = " Edges get reordered as they're built so we need to assign edge indices to"]
#[doc = " segments in a second pass."]
fn link_segments_to_edges(axis: &mut Axis) -> Result<(), Never> {
  let segments = axis.segments.as_mut_slice();

  for (edge_ix, edges_element) in <[_]>::iter(&axis.edges).enumerate() {
    let edge = edges_element;
    let Ok(mut ix) = console_core_number_conversion::wrapped::<_, u64>(edge.first_ix);
    let Ok(last_ix) = console_core_number_conversion::wrapped::<_, u64>(edge.last_ix);

    let Ok(link_steps) = console_core_number_conversion::fixed_index(segments.len());

    'inner_loop_2: for _step in 0..link_steps {
      let segment = match segments.font_record_mut(ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      segment.edge_ix = Some({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(edge_ix);
        migrated_value
      });

      match Equality::from(ix == last_ix) {
        Equality::Equal => break 'inner_loop_2,
        Equality::Unequal => {}
      }

      let Ok(()) = link_segments_to_edges_for_edges_element(&mut ix, last_ix, segment);
    }
  }

  Ok(())
}

fn link_segments_to_edges_for_edges_element(
  ix: &mut u64,
  last_ix: u64,
  segment: &mut crate::outline::autohint::topo::Segment,
) -> Result<(), Never> {
  *ix = match segment.edge_next_ix.map(|ix_2| {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(ix_2);
    migrated_value
  }) {
    Some(present) => present,
    None => last_ix,
  };
  Ok(())
}

#[doc = " Compute the edge properties based on the series of segments that make"]
#[doc = " up the edge."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2339>"]
fn compute_edge_properties(axis: &mut Axis) -> Result<(), Never> {
  let edges = axis.edges.as_mut_slice();
  let segments = axis.segments.as_slice();

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(edges.len());

  for edge_ix in 0..fixed_index {
    let mut roundness = 0;
    let mut straightness = 0;
    let edge = *match edges.font_record(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    let Ok(mut segment_ix) = console_core_number_conversion::wrapped::<_, u64>(edge.first_ix);
    let Ok(last_segment_ix) = console_core_number_conversion::wrapped::<_, u64>(edge.last_ix);

    let Ok(link_steps_next) = console_core_number_conversion::fixed_index(segments.len());

    'inner_loop_2: for _step in 0..link_steps_next {
      let segment = match segments.font_record(segment_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let next_segment_ix = segment.edge_next_ix;

      let Ok(contains) = segment.flags.contains(TopoFlags::ROUND);

      match contains {
        crate::explicit_answers::Membership::Included => {
          roundness = i32::wrapping_add(roundness, 1);
        }
        crate::explicit_answers::Membership::Excluded => {
          straightness = i32::wrapping_add(straightness, 1);
        }
      }

      let is_serif = match segment.serif_ix {
        Some(serif_ix) => {
          let serif = match segments.font_record(u64::from(serif_ix)) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(()),
          };
          let Ok(current) = console_core_number_conversion::wrapped::<_, u16>(edge_ix);
          serif.edge_ix.is_some_and(|other| other != current)
        }
        None => false,
      };

      let Ok(linked) = segment.link(segments);

      match (is_serif, linked.and_then(|candidate| candidate.edge_ix)) {
        (false, None) => {}
        _ => match set_edge_link(edges, segments, edge_ix, segment, Flag::from(is_serif)) {
          Ok(()) => (),
          Err(_out_of_bounds) => return Ok(()),
        },
      }

      match Equality::from(segment_ix == last_segment_ix) {
        Equality::Equal => break 'inner_loop_2,
        Equality::Unequal => {}
      }

      let Ok(()) = prepare_segment_ix(&mut segment_ix, last_segment_ix, next_segment_ix);
    }

    let edge_3 = match edges.font_record_mut(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    edge_3.flags = TopoFlags::NORMAL;

    match (roundness, roundness >= straightness) {
      (1.., true) => {
        edge_3.flags |= TopoFlags::ROUND;
      }
      _ => {}
    }

    let Ok(()) = prepare_edge_ix(edge_3);
  }

  Ok(())
}

fn prepare_segment_ix(
  segment_ix: &mut u64,
  last_segment_ix: u64,
  next_segment_ix: Option<u16>,
) -> Result<(), Never> {
  *segment_ix = match next_segment_ix.map(|ix| {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(ix);
    migrated_value
  }) {
    Some(present) => present,
    None => last_segment_ix,
  };
  Ok(())
}

fn prepare_edge_ix(edge_3: &mut Edge) -> Result<(), Never> {
  match Requirements::from(matches!(
    (&edge_3.serif_ix, &edge_3.link_ix),
    (Some(_), Some(_))
  )) {
    Requirements::Met => {
      edge_3.serif_ix = None;
    }
    Requirements::Unmet => {}
  }

  Ok(())
}

#[doc = " Compute all edges which lie within blue zones."]
#[doc = ""]
#[doc = " For Latin, this is only done for the vertical axis."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2503>"]
pub(crate) fn compute_blue_edges(
  axis: &mut Axis,
  scale: &Scale,
  unscaled_blues: &[UnscaledBlue],
  blues: &[ScaledBlue],
  group: ScriptGroup,
) -> Result<(), Never> {
  match (axis.dim, group) {
    (Dimension::Horizontal, ScriptGroup::Default) => return Ok(()),
    _ => {}
  }

  let axis_scale = match Equality::from(axis.dim == Dimension::Horizontal) {
    Equality::Equal => scale.x_scale,
    Equality::Unequal => scale.y_scale,
  };

  let Ok(fixed_mul_2) = fixed_mul(i32::wrapping_div(scale.units_per_em, 40), axis_scale);
  let initial_best_dest = fixed_mul_2.min(i32::wrapping_div(64, 2));

  for edge in &mut axis.edges {
    let mut best_blue = None;
    let mut best_is_neutral = false;
    let mut best_blue_idx = None;
    let mut best_blue_is_shoot = false;

    let mut best_dist = initial_best_dest;

    'inner_for_2: for (blue_ix, (unscaled_blue, blue)) in
      unscaled_blues.iter().zip(blues).enumerate()
    {
      match Flag::from(blue.is_active) {
        Flag::Clear => continue 'inner_for_2,
        Flag::Set => {}
      }

      let Ok(is_top_like) = blue.zones.is_top_like();
      let is_top = matches!(is_top_like, crate::explicit_answers::TopLikeClass::TopLike);
      let Ok(blue_is_neutral) = blue.zones.is_neutral();
      let is_neutral = matches!(
        blue_is_neutral,
        crate::explicit_answers::NeutralClass::Neutral
      );
      let is_major_dir = edge.dir == axis.major_dir;

      match (is_top == is_major_dir, is_neutral) {
        (true, false) => continue 'inner_for_2,
        _ => {}
      }

      let (ref_pos, matching_blue) = match Equality::from(group == ScriptGroup::Default) {
        Equality::Equal => (unscaled_blue.position, blue.position),
        Equality::Unequal => {
          let Ok(fpos_i32) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);

          match UpperBound::from(
            i32::wrapping_sub(fpos_i32, unscaled_blue.position).abs()
              > i32::wrapping_sub(fpos_i32, unscaled_blue.overshoot).abs(),
          ) {
            UpperBound::Above => (unscaled_blue.overshoot, blue.overshoot),
            UpperBound::NotAbove => (unscaled_blue.position, blue.position),
          }
        }
      };
      let Ok(fpos_i32_2) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
      let Ok(dist) = fixed_mul(i32::wrapping_sub(fpos_i32_2, ref_pos).abs(), axis_scale);

      match LowerBound::from(dist < best_dist) {
        LowerBound::Below => {
          best_dist = dist;
          best_blue = Some(matching_blue);
          best_is_neutral = is_neutral;
          let Ok(blue_ix_u16) = console_core_number_conversion::wrapped::<_, u16>(blue_ix);
          best_blue_idx = Some(blue_ix_u16);
          best_blue_is_shoot = false;
        }
        LowerBound::NotBelow => {}
      }

      match Equality::from(group == ScriptGroup::Default) {
        Equality::Unequal => continue 'inner_for_2,
        Equality::Equal => {}
      }

      let Ok(contains) = edge.flags.contains(TopoFlags::ROUND);

      match (contains, dist, is_neutral) {
        (crate::explicit_answers::Membership::Excluded, ..) | (_, 0, _) | (_, _, true) => {
          continue 'inner_for_2;
        }
        _ => {}
      }

      let Ok(fpos_i32_3) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
      let is_under_ref = fpos_i32_3 < unscaled_blue.position;

      match Flag::from(is_top ^ is_under_ref) {
        Flag::Clear => continue 'inner_for_2,
        Flag::Set => {}
      }

      let Ok(fpos_i32_4) = console_core_number_conversion::wrapped::<_, i32>(edge.fpos);
      let Ok(dist_2) = fixed_mul(
        i32::wrapping_sub(fpos_i32_4, unscaled_blue.overshoot).abs(),
        axis_scale,
      );

      match LowerBound::from(dist_2 < best_dist) {
        LowerBound::NotBelow => continue 'inner_for_2,
        LowerBound::Below => {}
      }

      best_dist = dist_2;
      best_blue = Some(blue.overshoot);
      best_is_neutral = is_neutral;
      let Ok(blue_ix_u16_2) = console_core_number_conversion::wrapped::<_, u16>(blue_ix);
      best_blue_idx = Some(blue_ix_u16_2);
      best_blue_is_shoot = true;
    }

    match best_blue {
      Some(best_blue_2) => {
        edge.blue_edge = Some(best_blue_2);
        edge.blue_provenance = Some(BlueProvenance {
          index: match best_blue_idx {
            Some(present) => present,
            None => 0,
          },
          is_shoot: best_blue_is_shoot,
        });

        match Flag::from(best_is_neutral) {
          Flag::Set => {
            edge.flags |= TopoFlags::NEUTRAL;
          }
          Flag::Clear => {}
        }
      }
      None => {}
    }
  }

  Ok(())
}

fn link_distance(
  axis: &Axis,
  edge: &Edge,
  link: &super::Segment,
  edge_distance_threshold: i32,
) -> Result<i32, console_core_font_reading::ReadError> {
  let Ok(first_ix) = console_core_number_conversion::wrapped::<_, u64>(edge.first_ix);
  let mut seg1 = axis.segments.font_record(first_ix)?;
  let mut dist2 = 0;

  let Ok(segment_steps) = console_core_number_conversion::fixed_index(axis.segments.len());

  for _step in 0..segment_steps {
    let Ok(seg1_link) = seg1.link(&axis.segments);

    match seg1_link.copied() {
      Some(link1) => {
        let Ok(pos_i32_2) = console_core_number_conversion::wrapped::<_, i32>(link.pos);
        let Ok(pos_i32_3) = console_core_number_conversion::wrapped::<_, i32>(link1.pos);
        dist2 = i32::wrapping_sub(pos_i32_2, pos_i32_3).abs();

        match Minimum::from(dist2 >= edge_distance_threshold) {
          Minimum::Reached => break,
          Minimum::NotReached => {}
        }
      }
      None => {}
    }

    let Ok(first_ix_u16) = console_core_number_conversion::wrapped::<_, u16>(first_ix);

    match Equality::from(seg1.edge_next_ix == Some(first_ix_u16)) {
      Equality::Equal => break,
      Equality::Unequal => {}
    }

    let Ok(explicit_value) = seg1.next_in_edge(&axis.segments);

    match explicit_value {
      Some(next) => {
        seg1 = next;
      }
      None => break,
    }
  }

  Ok(dist2)
}

fn set_edge_link(
  edges: &mut [Edge],
  segments: &[super::Segment],
  edge_ix: u64,
  segment: &super::Segment,
  serif: Flag,
) -> Result<(), console_core_font_reading::ReadError> {
  let current = edges.font_record(edge_ix)?;
  let Ok((edge_link, segment_link)) = set_segment_link(segment, serif, current);
  let target = match (edge_link, segment_link) {
    (Some(edge), Some(other)) => {
      let linked = edges.font_record(edge)?;
      let neighbor = segments.font_record(other)?;
      let gap = i32::from(current.fpos)
        .wrapping_sub(i32::from(linked.fpos))
        .abs();
      let distance = i32::from(segment.pos)
        .wrapping_sub(i32::from(neighbor.pos))
        .abs();

      match LowerBound::from(distance < gap) {
        LowerBound::Below => neighbor.edge_ix,
        LowerBound::NotBelow => Some(edge),
      }
    }
    (None, Some(other)) => {
      let neighbor = segments.font_record(other)?;
      neighbor.edge_ix
    }
    (_, None) => edge_link,
  };
  set_font_record_mut(edges, edge_ix, serif, target)
}

fn set_segment_link(
  segment: &super::Segment,
  serif: Flag,
  current: &Edge,
) -> Result<(Option<u16>, Option<u16>), Never> {
  Ok(match serif {
    Flag::Set => (current.serif_ix, segment.serif_ix),
    Flag::Clear => (current.link_ix, segment.link_ix),
  })
}

fn set_font_record_mut(
  edges: &mut [Edge],
  edge_ix: u64,
  serif: Flag,
  target: Option<u16>,
) -> Result<(), console_core_font_reading::ReadError> {
  let edge = edges.font_record_mut(edge_ix)?;

  match serif {
    Flag::Set => {
      edge.serif_ix = target;
      let index = target.ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let linked = edges.font_record_mut(index)?;
      linked.flags |= TopoFlags::SERIF;
    }
    Flag::Clear => edge.link_ix = target,
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{
    super::super::{
      metrics::{self, ScaledWidth},
      outline::Outline,
      shape::{Shaper, ShaperMode},
      style,
    },
    super::segments,
    *,
  };
  use crate::{MetadataProvider, attribute::Style};
  use console_core_font_reading::{FontRef, TableProvider, types::GlyphId};

  #[test]
  fn edges_default() -> Result<(), crate::outline::error::DrawError> {
    let expected_h_edges = EDGES_DEFAULT_EXPECTED_H_EDGES;
    let expected_v_edges = EDGES_DEFAULT_EXPECTED_V_EDGES;
    check_edges(
      console_core_font_fixtures::NOTOSERIFHEBREW_AUTOHINT_METRICS,
      {
        let Ok(value) = GlyphId::new(9);
        value
      },
      style::StyleClass::HEBR,
      &expected_h_edges,
      &expected_v_edges,
    )?;
    Ok(())
  }

  #[test]
  fn edges_cjk() -> Result<(), crate::outline::error::DrawError> {
    let expected_h_edges = EDGES_CJK_EXPECTED_H_EDGES;
    let expected_v_edges = EDGES_CJK_EXPECTED_V_EDGES;
    check_edges(
      console_core_font_fixtures::NOTOSERIFTC_AUTOHINT_METRICS,
      {
        let Ok(value) = GlyphId::new(9);
        value
      },
      style::StyleClass::HANI,
      &expected_h_edges,
      &expected_v_edges,
    )?;
    Ok(())
  }

  fn check_edges(
    font_data: &[u8],
    glyph_id: GlyphId,
    style_class: &'static style::StyleClass,
    expected_h_edges: &[Edge],
    expected_v_edges: &[Edge],
  ) -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let class = style_class;
    let Ok(unscaled_metrics) = metrics::compute_unscaled_style_metrics(
      &shaper,
      Default::default(),
      class,
      Default::default(),
    );
    let head = font.head()?;
    let Ok(units) = head.units_per_em();
    let Ok(scale) = metrics::Scale::new(
      crate::instance::PixelsPerEm(16.0),
      i32::from(units),
      Style::Normal,
      Default::default(),
      class.script.group,
    );
    let Ok(scaled_metrics) =
      metrics::scale_style_metrics(&unscaled_metrics, scale, Default::default());
    let glyphs = font.outline_glyphs();
    let Ok(glyphs_value) = glyphs.get(glyph_id);
    let glyph = glyphs_value.ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture glyph",
    ))?;
    let mut outline = Outline::default();
    outline.fill(&glyph, &[], Default::default())?;

    let Ok(horizontal_axis) = Axis::new(Dimension::Horizontal, outline.orientation);
    let Ok(vertical_axis) = Axis::new(Dimension::Vertical, outline.orientation);
    let mut axes = [horizontal_axis, vertical_axis];

    for ((axis, scaled), unscaled) in axes
      .iter_mut()
      .zip(&scaled_metrics.axes)
      .zip(&unscaled_metrics.axes)
    {
      let Ok(compute_segments) =
        segments::compute_segments(&mut outline, axis, class.script.group);
      matches!(
        compute_segments,
        crate::explicit_answers::SegmentBuild::Complete
      );
      let Ok(()) = segments::link_segments(&outline, axis, scaled.scale, class.script.group, {
        let Ok(explicit_value) = unscaled.max_width();
        explicit_value
      });
      let Ok(()) = compute_edges(
        axis,
        scaled,
        HintDirection::from(class.script.hint_top_to_bottom),
        {
          let [_, element, ..] = &scaled_metrics.axes;
          element
        }
        .scale,
        class.script.group,
      );
      let Ok(()) = compute_blue_edges(
        axis,
        &scale,
        &unscaled.blues,
        &scaled.blues,
        class.script.group,
      );
    }

    let [horizontal, vertical] = &axes;
    assert_eq!(horizontal.edges.as_slice(), expected_h_edges);
    assert_eq!(vertical.edges.as_slice(), expected_v_edges);

    Ok(())
  }

  const EDGES_CJK_EXPECTED_V_EDGES: [Edge; 9] = [
    Edge {
      fpos: -78,
      opos: -80,
      pos: -80,
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      blue_edge: Some(ScaledWidth {
        scaled: -80,
        fitted: -64,
      }),
      blue_provenance: Some(BlueProvenance {
        index: 1,
        is_shoot: false,
      }),
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 8,
      last_ix: 8,
    },
    Edge {
      fpos: 3,
      opos: 3,
      pos: 3,
      flags: TopoFlags::ROUND,
      dir: Direction::Right,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 4,
      last_ix: 4,
    },
    Edge {
      fpos: 133,
      opos: 136,
      pos: 136,
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 2,
      last_ix: 2,
    },
    Edge {
      fpos: 547,
      opos: 560,
      pos: 560,
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: Some(5),
      scale: 0,
      first_ix: 6,
      last_ix: 6,
    },
    Edge {
      fpos: 576,
      opos: 590,
      pos: 590,
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(5),
      serif_ix: None,
      scale: 0,
      first_ix: 5,
      last_ix: 5,
    },
    Edge {
      fpos: 576,
      opos: 590,
      pos: 590,
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(4),
      serif_ix: None,
      scale: 0,
      first_ix: 7,
      last_ix: 7,
    },
    Edge {
      fpos: 729,
      opos: 746,
      pos: 746,
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(7),
      serif_ix: None,
      scale: 0,
      first_ix: 1,
      last_ix: 1,
    },
    Edge {
      fpos: 758,
      opos: 776,
      pos: 776,
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(6),
      serif_ix: None,
      scale: 0,
      first_ix: 0,
      last_ix: 3,
    },
    Edge {
      fpos: 788,
      opos: 807,
      pos: 807,
      flags: TopoFlags::ROUND,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 9,
      last_ix: 9,
    },
  ];

  const EDGES_CJK_EXPECTED_H_EDGES: [Edge; 9] = [
    Edge {
      fpos: 138,
      opos: 141,
      pos: 141,
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(1),
      serif_ix: None,
      scale: 0,
      first_ix: 8,
      last_ix: 8,
    },
    Edge {
      fpos: 201,
      opos: 206,
      pos: 206,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(0),
      serif_ix: None,
      scale: 0,
      first_ix: 7,
      last_ix: 7,
    },
    Edge {
      fpos: 458,
      opos: 469,
      pos: 469,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 2,
      last_ix: 2,
    },
    Edge {
      fpos: 569,
      opos: 583,
      pos: 583,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: None,
      scale: 0,
      first_ix: 6,
      last_ix: 6,
    },
    Edge {
      fpos: 670,
      opos: 686,
      pos: 686,
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(6),
      serif_ix: None,
      scale: 0,
      first_ix: 1,
      last_ix: 1,
    },
    Edge {
      fpos: 693,
      opos: 710,
      pos: 710,
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: Some(7),
      scale: 0,
      first_ix: 4,
      last_ix: 4,
    },
    Edge {
      fpos: 731,
      opos: 749,
      pos: 749,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(4),
      serif_ix: None,
      scale: 0,
      first_ix: 0,
      last_ix: 0,
    },
    Edge {
      fpos: 849,
      opos: 869,
      pos: 869,
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(8),
      serif_ix: None,
      scale: 0,
      first_ix: 5,
      last_ix: 5,
    },
    Edge {
      fpos: 911,
      opos: 933,
      pos: 933,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(7),
      serif_ix: None,
      scale: 0,
      first_ix: 3,
      last_ix: 3,
    },
  ];

  const EDGES_DEFAULT_EXPECTED_V_EDGES: [Edge; 4] = [
    Edge {
      fpos: -240,
      opos: -246,
      pos: -246,
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      blue_edge: Some(ScaledWidth {
        scaled: -246,
        fitted: -256,
      }),
      blue_provenance: Some(BlueProvenance {
        index: 2,
        is_shoot: false,
      }),
      link_ix: None,
      serif_ix: Some(1),
      scale: 0,
      first_ix: 3,
      last_ix: 3,
    },
    Edge {
      fpos: 481,
      opos: 493,
      pos: 493,
      flags: TopoFlags::NORMAL,
      dir: Direction::Left,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(2),
      serif_ix: None,
      scale: 0,
      first_ix: 0,
      last_ix: 0,
    },
    Edge {
      fpos: 592,
      opos: 606,
      pos: 606,
      flags: TopoFlags(TopoFlags::ROUND.0 | TopoFlags::SERIF.0),
      dir: Direction::Right,
      blue_edge: Some(ScaledWidth {
        scaled: 606,
        fitted: 576,
      }),
      blue_provenance: Some(BlueProvenance {
        index: 0,
        is_shoot: false,
      }),
      link_ix: Some(1),
      serif_ix: None,
      scale: 0,
      first_ix: 2,
      last_ix: 2,
    },
    Edge {
      fpos: 647,
      opos: 663,
      pos: 663,
      flags: TopoFlags::NORMAL,
      dir: Direction::Right,
      blue_edge: None,
      blue_provenance: None,
      link_ix: None,
      serif_ix: Some(2),
      scale: 0,
      first_ix: 1,
      last_ix: 1,
    },
  ];

  const EDGES_DEFAULT_EXPECTED_H_EDGES: [Edge; 4] = [
    Edge {
      fpos: 15,
      opos: 15,
      pos: 15,
      flags: TopoFlags::ROUND,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(3),
      serif_ix: None,
      scale: 0,
      first_ix: 1,
      last_ix: 1,
    },
    Edge {
      fpos: 123,
      opos: 126,
      pos: 126,
      flags: TopoFlags::NORMAL,
      dir: Direction::Up,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(2),
      serif_ix: None,
      scale: 0,
      first_ix: 0,
      last_ix: 0,
    },
    Edge {
      fpos: 186,
      opos: 190,
      pos: 190,
      flags: TopoFlags::NORMAL,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(1),
      serif_ix: None,
      scale: 0,
      first_ix: 4,
      last_ix: 4,
    },
    Edge {
      fpos: 205,
      opos: 210,
      pos: 210,
      flags: TopoFlags::ROUND,
      dir: Direction::Down,
      blue_edge: None,
      blue_provenance: None,
      link_ix: Some(0),
      serif_ix: None,
      scale: 0,
      first_ix: 3,
      last_ix: 3,
    },
  ];
}
