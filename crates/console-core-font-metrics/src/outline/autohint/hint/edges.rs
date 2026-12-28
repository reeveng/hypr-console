//! Edge hinting.
//!
//! Let's actually do some grid fitting. Here we align edges to the pixel
//! grid. This is the final step before applying the edge adjustments to
//! the original outline points.

use crate::explicit_answers::{
  Alternatives, Flag, HintDirection, LowerBound, Maximum, Membership, Minimum, Presence,
  UpperBound,
};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_computer_concepts::Equality;
use console_core_font_reading::array::FontSlice;
use console_core_iteration::reject::*;
use console_core_never::Never;

use super::super::{
  ScaleFlags,
  metrics::{Scale, ScaledAxisMetrics, ScaledWidth, fixed_mul_div, pix_round},
  recorder::{EdgeAction, HintsRecorder},
  style::ScriptGroup,
  topo::{Axis, Dimension, Edge, TopoFlags},
};

#[doc = " Main Latin grid-fitting routine."]
#[doc = ""]
#[doc = " Note: this is one huge function in FreeType, broken up into several below."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2999>"]
pub(crate) fn hint_edges(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  hint_direction: HintDirection,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), Never> {
  let mut top_to_bottom_hinting = matches!(hint_direction, HintDirection::Descending);

  match Equality::from(axis.dim == Dimension::Vertical) {
    Equality::Unequal => {
      top_to_bottom_hinting = false;
    }
    Equality::Equal => {}
  }

  let Ok(anchor_ix) = align_edges_to_blues(axis, metrics, group, scale, recorder.as_deref_mut());

  let (serif_count, anchor_ix_2) = {
    let Ok(explicit_value) = align_stem_edges(
      axis,
      metrics,
      group,
      scale,
      HintDirection::from(top_to_bottom_hinting),
      anchor_ix,
      recorder.as_deref_mut(),
    );
    explicit_value
  };
  let Ok(()) = hint_edges_by_axis(axis, group);

  match (serif_count, anchor_ix_2) {
    (0, Some(_)) => {}
    _ => {
      let Ok(()) = align_remaining_edges(
        axis,
        group,
        HintDirection::from(top_to_bottom_hinting),
        serif_count,
        anchor_ix_2,
        recorder,
      );
    }
  }

  Ok(())
}

fn hint_edges_by_axis(axis: &mut Axis, group: ScriptGroup) -> Result<(), Never> {
  let edges = axis.edges.as_mut_slice();

  match (axis.dim, edges.len()) {
    (Dimension::Horizontal, 6 | 12) => {
      let Ok(()) = hint_lowercase_m(edges, group);
    }
    _ => {}
  }

  Ok(())
}

#[doc = " Align horizontal edges to blue zones."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L3030>"]
fn align_edges_to_blues(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<Option<u64>, Never> {
  let mut anchor_ix = None;

  match (group, axis.dim) {
    (ScriptGroup::Default, Dimension::Horizontal) => return Ok(anchor_ix),
    _ => {}
  }

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.edges.len());

  for edge_ix in 0..fixed_index {
    let mut linked_edge_to_align = None;

    let edges = axis.edges.as_mut_slice();
    let edge = match edges.font_record(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    };

    let Ok(contains) = edge.flags.contains(TopoFlags::DONE);

    match contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    let edge2_ix = edge.link_ix.map(|x| {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(x);
      migrated_value
    });
    let edge2 = edge2_ix.and_then(|ix| {
      let Ok(position) = console_core_number_conversion::index(ix);
      edges.get(position)
    });

    let neutral = match (edge.blue_edge.is_some(), edge2) {
      (true, Some(linked)) => match Presence::from(linked.blue_edge.is_some()) {
        Presence::Present => Some(linked),
        Presence::Absent => None,
      },
      _ => None,
    };

    let skip_ix = match neutral {
      Some(linked) => {
        let Ok(other) = linked.flags.contains(TopoFlags::NEUTRAL);
        let Ok(current) = edge.flags.contains(TopoFlags::NEUTRAL);

        match (other, current) {
          (Membership::Included, _) => edge2_ix,
          (Membership::Excluded, Membership::Included) => Some(edge_ix),
          (Membership::Excluded, Membership::Excluded) => None,
        }
      }
      None => None,
    };

    match skip_ix {
      Some(skip_ix_2) => {
        let skip_edge = match edges.font_record_mut(skip_ix_2) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        };
        skip_edge.blue_edge = None;
        skip_edge.flags &= !TopoFlags::NEUTRAL;
      }
      None => {}
    }

    let blue = match edges.font_record(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    }
    .blue_edge;
    let (blue_3, edge1_ix, edge2_ix_2) = match blue {
      Some(blue_2) => (blue_2, Some(edge_ix), edge2_ix),
      None => match edge2_ix.and_then(|ix| {
        let Ok(position) = console_core_number_conversion::index(ix);
        edges.get(position).and_then(|linked| linked.blue_edge)
      }) {
        Some(edge2_blue) => (edge2_blue, edge2_ix, Some(edge_ix)),
        None => (Default::default(), None, None),
      },
    };
    let edge1_ix_3 = match edge1_ix {
      Some(edge1_ix_2) => edge1_ix_2,
      None => continue,
    };

    let Ok(edges_contains) = match edges.font_record(edge1_ix_3) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    }
    .flags
    .contains(TopoFlags::DONE);

    match edges_contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    let edge1 = match edges.font_record_mut(edge1_ix_3) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    };
    edge1.pos = blue_3.fitted;
    edge1.flags |= TopoFlags::DONE;

    match recorder.as_mut() {
      Some(recorder_2) => {
        let action = match Presence::from(anchor_ix.is_some()) {
          Presence::Absent => EdgeAction::BlueAnchor,
          Presence::Present => EdgeAction::Blue,
        };
        let Ok(()) = recorder_2.record_edge(
          axis.dim,
          action,
          crate::outline::autohint::recorder::EdgeIndices {
            edge_ix: edge1_ix_3,
            edge2_ix: anchor_ix.is_none().then_some(edge_ix),
            edge3_ix: None,
            lower_bound_ix: None,
            upper_bound_ix: None,
          },
          match edges.font_record(edge1_ix_3) {
            Ok(element) => element,
            Err(_out_of_bounds) => return Ok(None),
          }
          .blue_provenance,
        );
      }
      None => {}
    }

    match edge2_ix_2 {
      Some(edge2_ix_3) => {
        let linked = match edges.font_record_mut(edge2_ix_3) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(None),
        };

        match Presence::from(linked.blue_edge.is_some()) {
          Presence::Absent => {
            linked.flags |= TopoFlags::DONE;
            linked_edge_to_align = Some((edge1_ix_3, edge2_ix_3));
          }
          Presence::Present => {}
        }
      }
      None => {}
    }

    match linked_edge_to_align {
      Some((edge1_ix_4, edge2_ix_4)) => {
        let Ok(()) = align_linked_edge(
          axis,
          metrics,
          group,
          scale,
          self::AlignLinkedEdgeArguments {
            base_edge_ix: edge1_ix_4,
            stem_edge_ix: edge2_ix_4,
          },
          recorder.as_deref_mut(),
        );
      }
      None => {}
    }

    match Presence::from(anchor_ix.is_some()) {
      Presence::Absent => {
        anchor_ix = Some(edge_ix);
      }
      Presence::Present => {}
    }
  }

  Ok(anchor_ix)
}

#[doc = " Align stem edges, trying to main relative order of stems in the glyph."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L3123>"]
fn align_stem_edges(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  hint_direction: HintDirection,
  mut anchor_ix: Option<u64>,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(u64, Option<u64>), Never> {
  let mut serif_count = 0;
  let mut last_stem_pos: Option<i32> = None;
  let mut delta = 0;

  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.edges.len());

  for edge_ix in 0..fixed_index {
    let (edge_flags, edge_link_ix, edge_pos, edge2_pos_for_cjk, edge2_has_blue) = {
      let edges = axis.edges.as_slice();
      let edge = match edges.font_record(edge_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
      };
      let link_ix = edge.link_ix.map(|ix| {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(ix);
        migrated_value
      });
      let (edge2_pos, edge2_has_blue) = {
        let Ok(i32bool) = align_stem_edges_link_ix(edges, link_ix);
        i32bool
      };
      (edge.flags, link_ix, edge.pos, edge2_pos, edge2_has_blue)
    };

    let Ok(contains) = edge_flags.contains(TopoFlags::DONE);

    match contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    let edge2_ix = match edge_link_ix {
      Some(edge2_ix) => edge2_ix,
      None => {
        serif_count = u64::wrapping_add(serif_count, 1);
        continue;
      }
    };

    match (group, last_stem_pos) {
      (ScriptGroup::Cjk | ScriptGroup::Indic, Some(last_pos)) => {
        let start = edge_pos.min(edge2_pos_for_cjk);

        match LowerBound::from(start < last_pos.wrapping_add(64)) {
          LowerBound::Below => {
            serif_count = serif_count.wrapping_add(1);
            continue;
          }
          LowerBound::NotBelow => {}
        }
      }
      _ => {}
    }

    match Flag::from(edge2_has_blue) {
      Flag::Set => {
        let Ok(()) = align_linked_edge(
          axis,
          metrics,
          group,
          scale,
          self::AlignLinkedEdgeArguments {
            base_edge_ix: edge2_ix,
            stem_edge_ix: edge_ix,
          },
          recorder.as_deref_mut(),
        );
        match axis.edges.font_record_mut(edge_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        }
        .flags |= TopoFlags::DONE;
        continue;
      }
      Flag::Clear => {}
    }

    let edges = axis.edges.as_mut_slice();

    match (
      Equality::from(group == ScriptGroup::Default),
      anchor_ix,
      LowerBound::from(edge2_ix < edge_ix),
    ) {
      (Equality::Equal, Some(anchor_ix_2), _) => {
        match align_anchored_stem(
          axis,
          metrics,
          scale,
          StemEdges { edge_ix, edge2_ix },
          recorder.as_deref_mut(),
          anchor_ix_2,
          hint_direction,
        ) {
          Ok(()) => {}
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        }
      }
      (Equality::Equal, None, _) => {
        match align_first_stem(
          axis,
          metrics,
          scale,
          StemEdges { edge_ix, edge2_ix },
          recorder.as_deref_mut(),
        ) {
          Ok(()) => {}
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        }

        anchor_ix = Some(edge_ix);
      }
      (Equality::Unequal, _, LowerBound::Below) => {
        last_stem_pos = Some(edge_pos);
        match edges.font_record_mut(edge_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        }
        .flags |= TopoFlags::DONE;
        let Ok(()) = align_linked_edge(
          axis,
          metrics,
          group,
          scale,
          self::AlignLinkedEdgeArguments {
            base_edge_ix: edge2_ix,
            stem_edge_ix: edge_ix,
          },
          recorder.as_deref_mut(),
        );
        continue;
      }
      (Equality::Unequal, _, LowerBound::NotBelow) => {
        let Ok(adjustment) = hint_normal_stem_cjk(
          axis,
          metrics,
          group,
          scale,
          StemEdges { edge_ix, edge2_ix },
          delta,
        );

        let Ok(()) = align_stem_edges_for_edge_ix(axis, anchor_ix, &mut delta, adjustment);

        anchor_ix = Some(edge_ix);
        match axis.edges.font_record_mut(edge_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        }
        .flags |= TopoFlags::DONE;
        let edge2 = match axis.edges.font_record_mut(edge2_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok((serif_count, anchor_ix)),
        };
        edge2.flags |= TopoFlags::DONE;
        last_stem_pos = Some(edge2.pos);
      }
    }
  }

  Ok((serif_count, anchor_ix))
}

fn align_stem_edges_link_ix(edges: &[Edge], link_ix: Option<u64>) -> Result<(i32, bool), Never> {
  Ok(
    match link_ix.and_then(|ix| {
      let Ok(position) = console_core_number_conversion::index(ix);
      edges.get(position)
    }) {
      Some(linked) => (linked.pos, linked.blue_edge.is_some()),
      None => (0, false),
    },
  )
}

fn align_stem_edges_for_edge_ix(
  axis: &mut Axis,
  anchor_ix: Option<u64>,
  delta: &mut i32,
  adjustment: i32,
) -> Result<(), Never> {
  match (axis.dim, anchor_ix) {
    (Dimension::Horizontal, None) => *delta = adjustment,
    _ => {}
  }

  Ok(())
}

#[doc = " Make sure that lowercase m's maintain symmetry."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L3365>"]
fn hint_lowercase_m(edges: &mut [Edge], group: ScriptGroup) -> Result<(), Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(edges.len());
  let (edge1_ix, edge2_ix, edge3_ix) = {
    let Ok(u64u64u) = select_vertical_stems(fixed_index);
    u64u64u
  };
  let edge1 = match edges.font_record(edge1_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let edge2 = match edges.font_record(edge2_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let edge3 = match edges.font_record(edge3_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let dist1 = i32::wrapping_sub(edge2.opos, edge1.opos);
  let dist2 = i32::wrapping_sub(edge3.opos, edge2.opos);
  let span = i32::wrapping_sub(dist1, dist2).abs();

  match Equality::from(group == ScriptGroup::Default) {
    Equality::Unequal => {
      for (edge, ix) in [(edge1, edge1_ix), (edge2, edge2_ix), (edge3, edge3_ix)] {
        match Equality::from(
          edge.link_ix
            == Some({
              let Ok(migrated_value) =
                console_core_number_conversion::wrapped::<_, u16>(u64::wrapping_add(ix, 1));
              migrated_value
            }),
        ) {
          Equality::Unequal => return Ok(()),
          Equality::Equal => {}
        }
      }
    }
    Equality::Equal => {}
  }

  match LowerBound::from(span < 8) {
    LowerBound::NotBelow => return Ok(()),
    LowerBound::Below => {}
  }

  let delta = i32::wrapping_sub(
    edge3.pos,
    i32::wrapping_sub(i32::wrapping_mul(2, edge2.pos), edge1.pos),
  );
  let link_ix = edge3.link_ix.map(|ix| {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(ix);
    migrated_value
  });
  let edge3_2 = match edges.font_record_mut(edge3_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  edge3_2.pos = i32::wrapping_sub(edge3_2.pos, delta);
  edge3_2.flags |= TopoFlags::DONE;

  match link_ix {
    Some(link_ix_2) => {
      let link = match edges.font_record_mut(link_ix_2) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      link.pos = i32::wrapping_sub(link.pos, delta);
      link.flags |= TopoFlags::DONE;
    }
    None => {}
  }

  match Equality::from(
    {
      let Ok(length) = console_core_number_conversion::fixed_index(edges.len());
      length
    } == 12,
  ) {
    Equality::Unequal => return Ok(()),
    Equality::Equal => {}
  }

  hint_lowercase_m_with_delta(edges, delta)
}

fn select_vertical_stems(fixed_index: u64) -> Result<(u64, u64, u64), Never> {
  Ok(match Equality::from(fixed_index == 6) {
    Equality::Equal => (0, 2, 4),
    Equality::Unequal => (1, 5, 9),
  })
}

fn hint_lowercase_m_with_delta(edges: &mut [Edge], delta: i32) -> Result<(), Never> {
  {
    let explicit_numeric_amount_27782 = delta;
    let explicit_numeric_target_27782 = &mut (match edges.get_mut(8) {
      Some(element) => element,
      None => return Ok(()),
    }
    .pos);
    *explicit_numeric_target_27782 = i32::wrapping_sub(
      *explicit_numeric_target_27782,
      explicit_numeric_amount_27782,
    );
  };

  {
    let explicit_numeric_amount_27817 = delta;
    let explicit_numeric_target_27817 = &mut (match edges.get_mut(11) {
      Some(element) => element,
      None => return Ok(()),
    }
    .pos);
    *explicit_numeric_target_27817 = i32::wrapping_sub(
      *explicit_numeric_target_27817,
      explicit_numeric_amount_27817,
    );
  };

  Ok(())
}

#[doc = " Align serif and single segment edges."]
fn align_remaining_edges(
  axis: &mut Axis,
  group: ScriptGroup,
  hint_direction: HintDirection,
  serif_count: u64,
  anchor_ix: Option<u64>,
  recorder: Option<&mut HintsRecorder>,
) -> Result<(), Never> {
  match group {
    ScriptGroup::Default => {
      align_remaining_latin_edges(axis, hint_direction, anchor_ix, recorder)
    }
    ScriptGroup::Cjk | ScriptGroup::Indic => align_remaining_cjk_edges(axis, serif_count),
  }
}

#[derive(Copy, Clone, PartialEq)]
enum LinkDir {
  Prev,
  Next,
}

#[doc = " Helper to adjust links based on hinting direction."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L3499>"]
fn adjust_link(
  edges: &mut [Edge],
  dim: Dimension,
  edge_ix: u64,
  link_dir: LinkDir,
  hint_direction: HintDirection,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<Option<()>, Never> {
  let top_to_bottom_hinting = matches!(hint_direction, HintDirection::Descending);

  let edge = match edges.font_record(edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(None),
  };
  let (edge2, prev_edge) = match Equality::from(link_dir == LinkDir::Next) {
    Equality::Equal => {
      let edge2 = match edges.font_record(edge_ix.wrapping_add(1)) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };

      let Ok(contains) = edge2.flags.contains(TopoFlags::DONE);

      match contains {
        Membership::Excluded => return Ok(None),
        Membership::Included => {}
      }

      (edge2, {
        let checked_value = match edges.font_record(match edge_ix.checked_sub(1) {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        }) {
          Ok(explicit_value) => explicit_value,
          Err(_out_of_bounds) => return Ok(None),
        };
        checked_value
      })
    }
    Equality::Unequal => {
      let edge_2 = match edges.font_record(match edge_ix.checked_sub(1) {
        Some(explicit_value) => explicit_value,
        None => return Ok(None),
      }) {
        Ok(explicit_value) => explicit_value,
        Err(_out_of_bounds) => return Ok(None),
      };
      (edge_2, edge_2)
    }
  };
  let pos1 = edge.pos;
  let pos2 = edge2.pos;
  let order_check = match (link_dir, top_to_bottom_hinting) {
    (LinkDir::Prev, true) | (LinkDir::Next, false) => pos1 > pos2,
    (LinkDir::Prev, false) | (LinkDir::Next, true) => pos1 < pos2,
  };

  match Flag::from(order_check) {
    Flag::Clear => return Ok(None),
    Flag::Set => {}
  }

  let link = {
    let Ok(explicit_value) = edge.link(edges);

    match explicit_value {
      Some(explicit_value_2) => explicit_value_2,
      None => return Ok(None),
    }
  };

  match UpperBound::from(i32::wrapping_sub(link.pos, prev_edge.pos).abs() > 16) {
    UpperBound::Above => {
      let new_pos = edge2.pos;
      match edges.font_record_mut(edge_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(None),
      }
      .pos = new_pos;

      let Ok(()) = adjust_link_recorder(dim, edge_ix, &mut recorder);
    }
    UpperBound::NotAbove => {}
  }

  Ok(Some(()))
}

fn adjust_link_recorder(
  dim: Dimension,
  edge_ix: u64,
  recorder: &mut Option<&mut HintsRecorder>,
) -> Result<(), Never> {
  match recorder.as_mut() {
    Some(recorder_2) => {
      let Ok(()) = recorder_2.record_edge(
        dim,
        EdgeAction::Bound,
        crate::outline::autohint::recorder::EdgeIndices {
          edge_ix,
          edge2_ix: None,
          edge3_ix: None,
          lower_bound_ix: None,
          upper_bound_ix: None,
        },
        None,
      );
    }
    None => {}
  }

  Ok(())
}

#[must_use]
fn latin_remaining_bounds(edges: &[Edge], edge_ix: u64) -> Result<[Option<u64>; 2], Never> {
  let upper_bound = edge_ix.checked_add(1).reject(|next| {
    let Ok(position) = console_core_number_conversion::index(*next);

    !edges.get(position).is_some_and(|edge| {
      let Ok(done) = edge.flags.contains(TopoFlags::DONE);

      matches!(done, Membership::Included)
    })
  });

  Ok([edge_ix.checked_sub(1), upper_bound])
}

#[doc = " Returns the indices of the \"completed\" edges before and after the given"]
#[doc = " edge index."]
#[must_use]
fn find_bounding_completed_edges(edges: &[Edge], ix: u64) -> Result<[Option<u64>; 2], Never> {
  let Ok(indices_to) = console_core_number_conversion::indices_to(..ix);
  let before_ix = match edges.get(indices_to) {
    Some(present) => present,
    None => &[],
  }
  .iter()
  .enumerate()
  .rev()
  .flat_map(|(ix_2, edge)| {
    let Ok(contains) = edge.flags.contains(TopoFlags::DONE);

    let Ok(position) = console_core_number_conversion::fixed_index(ix_2);
    matches!(contains, Membership::Included).then_some(position)
  })
  .next();
  let after_ix = edges
    .iter()
    .enumerate()
    .skip({
      let Ok(position) = console_core_number_conversion::index(ix.wrapping_add(1));
      position
    })
    .flat_map(|(ix_3, edge)| {
      let Ok(contains) = edge.flags.contains(TopoFlags::DONE);

      let Ok(position) = console_core_number_conversion::fixed_index(ix_3);
      matches!(contains, Membership::Included).then_some(position)
    })
    .next();

  Ok([before_ix, after_ix])
}

#[doc = " Snap a scaled width to one of the standard widths."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2697>"]
#[must_use]
fn snap_width(widths: &[ScaledWidth], width: i32) -> Result<i32, Never> {
  let Ok(ref_width) = snap_width_ref_width(widths, width);
  let Ok(scaled) = pix_round(ref_width);

  Ok(match Minimum::from(width >= ref_width) {
    Minimum::Reached => match LowerBound::from(width < i32::wrapping_add(scaled, 48)) {
      LowerBound::Below => ref_width,
      LowerBound::NotBelow => width,
    },
    Minimum::NotReached => match UpperBound::from(width > i32::wrapping_sub(scaled, 48)) {
      UpperBound::Above => ref_width,
      UpperBound::NotAbove => width,
    },
  })
}

fn snap_width_ref_width(widths: &[ScaledWidth], width: i32) -> Result<i32, Never> {
  let (_, ref_width) = widths.iter().fold(
    (i32::wrapping_add(i32::wrapping_add(64, 32), 2), width),
    |(best_dist, ref_width), candidate| {
      let dist = i32::wrapping_sub(width, candidate.scaled).abs();

      match LowerBound::from(dist < best_dist) {
        LowerBound::Below => (dist, candidate.scaled),
        LowerBound::NotBelow => (best_dist, ref_width),
      }
    },
  );
  Ok(ref_width)
}

#[doc = " Compute the snapped width of a given stem."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2746>"]
#[must_use]
fn stem_width(
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  StemWidthArguments { width, base_delta }: StemWidthArguments,
  base_flags: TopoFlags,
  stem_flags: TopoFlags,
) -> Result<i32, Never> {
  let Ok(contains) = scale.flags.contains(ScaleFlags::STEM_ADJUST);

  match (contains, group, metrics.width_metrics.is_extra_light) {
    (Membership::Excluded, ..) | (_, ScriptGroup::Default, true) => return Ok(width),
    _ => {}
  }

  let is_vertical = metrics.dim == Dimension::Vertical;
  let Ok(sign) = stem_width_sign(width);
  let mut dist = width.abs();

  let Ok(snap) = stem_width_snap(metrics);
  let Ok(snapping) = scale.flags.contains(snap);

  match snapping {
    Membership::Excluded => {
      return unsnapped_stem_width(
        metrics,
        group,
        scale,
        StemWidthArguments { width, base_delta },
        base_flags,
        stem_flags,
      );
    }
    Membership::Included => {
      let Ok(snapped) = snapped_stem_distance(
        metrics,
        group,
        scale,
        crate::explicit_answers::Orientation::from(is_vertical),
        dist,
      );
      dist = snapped;
    }
  }

  Ok(i32::wrapping_mul(dist, sign))
}

fn stem_width_sign(width: i32) -> Result<i32, Never> {
  Ok(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(width),
      &::core::convert::identity(0),
    ) {
      ::core::cmp::Ordering::Less => -1,
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => 1,
    },
  )
}

fn stem_width_snap(metrics: &ScaledAxisMetrics) -> Result<ScaleFlags, Never> {
  Ok(match metrics.dim {
    Dimension::Vertical => ScaleFlags::VERTICAL_SNAP,
    Dimension::Horizontal => ScaleFlags::HORIZONTAL_SNAP,
  })
}

struct StemWidthArguments {
  width: i32,
  base_delta: i32,
}

#[doc = " Align one stem edge relative to previous stem edge."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2943>"]
fn align_linked_edge(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  AlignLinkedEdgeArguments {
    base_edge_ix,
    stem_edge_ix,
  }: AlignLinkedEdgeArguments,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), Never> {
  let edges = axis.edges.as_mut_slice();
  let base_edge = match edges.font_record(base_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let stem_edge = match edges.font_record(stem_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let width = i32::wrapping_sub(stem_edge.opos, base_edge.opos);
  let base_delta = i32::wrapping_sub(base_edge.pos, base_edge.opos);
  let Ok(fitted_width) = stem_width(
    metrics,
    group,
    scale,
    self::StemWidthArguments { width, base_delta },
    base_edge.flags,
    stem_edge.flags,
  );
  match edges.font_record_mut(stem_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  }
  .pos = i32::wrapping_add(base_edge.pos, fitted_width);

  match recorder.as_mut() {
    Some(recorder_2) => {
      let Ok(()) = recorder_2.record_edge(
        axis.dim,
        EdgeAction::Link,
        crate::outline::autohint::recorder::EdgeIndices {
          edge_ix: base_edge_ix,
          edge2_ix: Some(stem_edge_ix),
          edge3_ix: None,
          lower_bound_ix: None,
          upper_bound_ix: None,
        },
        None,
      );
    }
    None => {}
  }

  Ok(())
}

struct AlignLinkedEdgeArguments {
  base_edge_ix: u64,
  stem_edge_ix: u64,
}

#[doc = " Shift the serif edge by the adjustment made to base edge."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/aflatin.c#L2975>"]
fn align_serif_edge(
  axis: &mut Axis,
  AlignSerifEdgeArguments {
    base_edge_ix,
    serif_edge_ix,
  }: AlignSerifEdgeArguments,
) -> Result<(), Never> {
  let edges = axis.edges.as_mut_slice();
  let base_edge = match edges.font_record(base_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  let serif_edge = match edges.font_record(serif_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  };
  match edges.font_record_mut(serif_edge_ix) {
    Ok(element) => element,
    Err(_out_of_bounds) => return Ok(()),
  }
  .pos = i32::wrapping_add(
    base_edge.pos,
    i32::wrapping_sub(serif_edge.opos, base_edge.opos),
  );

  Ok(())
}

struct AlignSerifEdgeArguments {
  base_edge_ix: u64,
  serif_edge_ix: u64,
}

#[doc = " Adjusts both edges of a stem and returns the delta."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afcjk.c#L1678>"]
fn hint_normal_stem_cjk(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  StemEdges { edge_ix, edge2_ix }: StemEdges,
  anchor: i32,
) -> Result<i32, Never> {
  let (edge, edge2) = match (
    axis.edges.font_record(edge_ix),
    axis.edges.font_record(edge2_ix),
  ) {
    (Ok(first), Ok(second)) => (*first, *second),
    _ => return Ok(0),
  };
  let Ok(contains) = scale.flags.contains(ScaleFlags::STEM_ADJUST);
  let do_stem_adjust = matches!(contains, Membership::Included);
  let Ok(threshold) = stem_threshold(axis, &edge, &edge2, Flag::from(do_stem_adjust));
  let original_len = i32::wrapping_sub(edge2.opos, edge.opos);
  let Ok(cur_len) = stem_width(
    metrics,
    group,
    scale,
    self::StemWidthArguments {
      width: original_len,
      base_delta: 0,
    },
    edge.flags,
    edge2.flags,
  );
  let midpoint = i32::wrapping_add(edge.opos, edge2.opos).wrapping_div(2);
  let original_center = midpoint.wrapping_add(anchor);
  let cur_pos1 = i32::wrapping_sub(original_center, i32::wrapping_div(cur_len, 2));
  let cur_pos2 = i32::wrapping_add(cur_pos1, cur_len);
  let finish = |axis_2: &mut Axis, amount: i32| {
    finish_cjk_stem(
      axis_2,
      StemEdges { edge_ix, edge2_ix },
      Flag::from(do_stem_adjust),
      LowerBound::from(edge.opos < edge2.opos),
      (cur_pos1, cur_len),
      amount,
    )
  };
  let mut d_off1 = cur_pos1 & 63;
  let mut d_off2 = cur_pos2 & 63;
  let mut delta = 0;

  match Alternatives::from([&d_off1, &d_off2].contains(&&0)) {
    Alternatives::Any => return finish(axis, delta),
    Alternatives::None => {}
  }

  let mut u_off1 = i32::wrapping_sub(64, d_off1);
  let mut u_off2 = i32::wrapping_sub(64, d_off2);

  match Maximum::from(cur_len <= threshold) {
    Maximum::Within => {
      match LowerBound::from(d_off2 < cur_len) {
        LowerBound::Below => {
          delta = match Maximum::from(u_off1 <= d_off2) {
            Maximum::Within => u_off1,
            Maximum::Outside => (d_off2).wrapping_neg(),
          };
        }
        LowerBound::NotBelow => {}
      }

      return finish(axis, delta);
    }
    Maximum::Outside => {}
  }

  let largest_offset = d_off1.max(u_off1).max(d_off2).max(u_off2);

  match (threshold, largest_offset >= threshold) {
    (..64, true) => return finish(axis, delta),
    _ => {}
  }

  let mut offset = cur_len & 63;

  match LowerBound::from(offset < 32) {
    LowerBound::Below => match Alternatives::from(u_off1.min(d_off2) <= offset) {
      Alternatives::Any => return finish(axis, delta),
      Alternatives::None => {}
    },
    LowerBound::NotBelow => {
      offset = i32::wrapping_sub(64, threshold);
    }
  }

  d_off1 = i32::wrapping_sub(threshold, u_off1);
  u_off1 = i32::wrapping_sub(u_off1, offset);
  u_off2 = i32::wrapping_sub(threshold, d_off2);
  d_off2 = i32::wrapping_sub(d_off2, offset);

  match Maximum::from(d_off1 <= u_off1) {
    Maximum::Within => {
      u_off1 = (d_off1).wrapping_neg();
    }
    Maximum::Outside => {}
  }

  match Maximum::from(d_off2 <= u_off2) {
    Maximum::Within => {
      u_off2 = (d_off2).wrapping_neg();
    }
    Maximum::Outside => {}
  }

  match Maximum::from(u_off1.abs() <= u_off2.abs()) {
    Maximum::Within => {
      delta = u_off1;
    }
    Maximum::Outside => {
      delta = u_off2;
    }
  }

  finish(axis, delta)
}

struct StemEdges {
  edge_ix: u64,
  edge2_ix: u64,
}

fn stem_threshold(axis: &Axis, edge: &Edge, edge2: &Edge, adjust: Flag) -> Result<i32, Never> {
  const MAX_HORIZONTAL_GAP: i32 = 9;
  const MAX_VERTICAL_GAP: i32 = 15;
  let threshold_delta = match adjust {
    Flag::Set => 0,
    Flag::Clear => {
      let delta = match Equality::from(axis.dim == Dimension::Vertical) {
        Equality::Equal => MAX_HORIZONTAL_GAP,
        Equality::Unequal => MAX_VERTICAL_GAP,
      };

      let Ok(edge_contains) = edge.flags.contains(TopoFlags::ROUND);

      let Ok(second_round) = edge2.flags.contains(TopoFlags::ROUND);

      match (edge_contains, second_round) {
        (Membership::Included, Membership::Included) => delta,
        _ => i32::wrapping_div(delta, 3),
      }
    }
  };
  Ok(i32::wrapping_sub(64, threshold_delta))
}

fn align_anchored_stem(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  scale: &Scale,
  StemEdges { edge_ix, edge2_ix }: StemEdges,
  mut recorder: Option<&mut HintsRecorder>,
  anchor_ix_2: u64,
  hint_direction: HintDirection,
) -> Result<(), console_core_font_reading::ReadError> {
  let edges = axis.edges.as_mut_slice();
  let group = ScriptGroup::Default;
  let anchor = edges.font_record(anchor_ix_2)?;
  let edge = ::core::result::Result::<&_, _>::copied(edges.font_record(edge_ix))?;
  let edge2 = ::core::result::Result::<&_, _>::copied(edges.font_record(edge2_ix))?;
  let original_pos = i32::wrapping_add(anchor.pos, i32::wrapping_sub(edge.opos, anchor.opos));
  let original_len = i32::wrapping_sub(edge2.opos, edge.opos);
  let original_center = i32::wrapping_add(original_pos, i32::wrapping_shr(original_len, 1_u32));
  let Ok(cur_len) = stem_width(
    metrics,
    group,
    scale,
    self::StemWidthArguments {
      width: original_len,
      base_delta: 0,
    },
    edge.flags,
    edge2.flags,
  );

  let Ok(edge2_contains) = edge2.flags.contains(TopoFlags::DONE);

  match edge2_contains {
    Membership::Included => {
      let new_pos = i32::wrapping_sub(edge2.pos, cur_len);
      let first_edge_target = edges.font_record_mut(edge_ix)?;
      first_edge_target.pos = new_pos;

      match recorder.as_mut() {
        Some(recorder_2) => {
          let Ok(()) = recorder_2.record_edge(
            axis.dim,
            EdgeAction::Adjust,
            crate::outline::autohint::recorder::EdgeIndices {
              edge_ix,
              edge2_ix: Some(edge2_ix),
              edge3_ix: None,
              lower_bound_ix: edge_ix.checked_sub(1),
              upper_bound_ix: None,
            },
            None,
          );
        }
        None => {}
      }
    }
    Membership::Excluded => match LowerBound::from(cur_len < 96) {
      LowerBound::Below => {
        let Ok(cur_pos1) = pix_round(original_center);
        let (u_off, d_off) = {
          let Ok(i32i) = align_anchored_stem_cur_len(cur_len);
          i32i
        };
        let delta1 = i32::wrapping_sub(original_center, i32::wrapping_sub(cur_pos1, u_off)).abs();
        let delta2 = i32::wrapping_sub(original_center, i32::wrapping_add(cur_pos1, d_off)).abs();
        let cur_pos1_2 = match LowerBound::from(delta1 < delta2) {
          LowerBound::Below => i32::wrapping_sub(cur_pos1, u_off),
          LowerBound::NotBelow => i32::wrapping_add(cur_pos1, d_off),
        };
        let first_edge_target = edges.font_record_mut(edge_ix)?;
        first_edge_target.pos = i32::wrapping_sub(cur_pos1_2, i32::wrapping_div(cur_len, 2));
        let second_edge_target = edges.font_record_mut(edge2_ix)?;
        second_edge_target.pos = i32::wrapping_add(cur_pos1_2, i32::wrapping_div(cur_len, 2));

        match recorder.as_mut() {
          Some(recorder_3) => {
            let Ok(()) = recorder_3.record_edge(
              axis.dim,
              EdgeAction::Stem,
              crate::outline::autohint::recorder::EdgeIndices {
                edge_ix,
                edge2_ix: Some(edge2_ix),
                edge3_ix: None,
                lower_bound_ix: edge_ix.checked_sub(1),
                upper_bound_ix: None,
              },
              None,
            );
          }
          None => {}
        }
      }
      LowerBound::NotBelow => {
        let Ok(cur_pos1) = pix_round(original_pos);
        let delta1 = i32::wrapping_sub(
          i32::wrapping_add(cur_pos1, i32::wrapping_shr(cur_len, 1_u32)),
          original_center,
        )
        .abs();
        let Ok(pix_round_2) = pix_round(i32::wrapping_add(original_pos, original_len));
        let cur_pos2 = i32::wrapping_sub(pix_round_2, cur_len);
        let delta2 = i32::wrapping_sub(
          i32::wrapping_add(cur_pos2, i32::wrapping_shr(cur_len, 1_u32)),
          original_center,
        )
        .abs();
        let new_pos = match LowerBound::from(delta1 < delta2) {
          LowerBound::Below => cur_pos1,
          LowerBound::NotBelow => cur_pos2,
        };
        let new_pos2 = i32::wrapping_add(new_pos, cur_len);
        let first_edge_target = edges.font_record_mut(edge_ix)?;
        first_edge_target.pos = new_pos;
        let second_edge_target = edges.font_record_mut(edge2_ix)?;
        second_edge_target.pos = new_pos2;

        match recorder.as_mut() {
          Some(recorder_4) => {
            let Ok(()) = recorder_4.record_edge(
              axis.dim,
              EdgeAction::Stem,
              crate::outline::autohint::recorder::EdgeIndices {
                edge_ix,
                edge2_ix: Some(edge2_ix),
                edge3_ix: None,
                lower_bound_ix: edge_ix.checked_sub(1),
                upper_bound_ix: None,
              },
              None,
            );
          }
          None => {}
        }
      }
    },
  }

  let first_edge_flags = edges.font_record_mut(edge_ix)?;
  first_edge_flags.flags |= TopoFlags::DONE;
  let second_edge_flags = edges.font_record_mut(edge2_ix)?;
  second_edge_flags.flags |= TopoFlags::DONE;

  match UpperBound::from(edge_ix > 0) {
    UpperBound::Above => {
      let Ok(_link_adjustment) = adjust_link(
        edges,
        axis.dim,
        edge_ix,
        LinkDir::Prev,
        hint_direction,
        recorder,
      );
    }
    UpperBound::NotAbove => {}
  }

  Ok(())
}

fn align_anchored_stem_cur_len(cur_len: i32) -> Result<(i32, i32), Never> {
  Ok(match Maximum::from(cur_len <= 64) {
    Maximum::Within => (32, 32),
    Maximum::Outside => (38, 26),
  })
}

fn align_first_stem(
  axis: &mut Axis,
  metrics: &ScaledAxisMetrics,
  scale: &Scale,
  StemEdges { edge_ix, edge2_ix }: StemEdges,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), console_core_font_reading::ReadError> {
  let edges = axis.edges.as_mut_slice();
  let group = ScriptGroup::Default;
  let edge = ::core::result::Result::<&_, _>::copied(edges.font_record(edge_ix))?;
  let edge2 = ::core::result::Result::<&_, _>::copied(edges.font_record(edge2_ix))?;
  let original_len = i32::wrapping_sub(edge2.opos, edge.opos);
  let Ok(cur_len) = stem_width(
    metrics,
    group,
    scale,
    self::StemWidthArguments {
      width: original_len,
      base_delta: 0,
    },
    edge.flags,
    edge2.flags,
  );

  let Ok((u_off, d_off)) = align_first_stem_u_off(cur_len);

  match LowerBound::from(cur_len < 96) {
    LowerBound::Below => {
      let original_center = i32::wrapping_add(edge.opos, i32::wrapping_shr(original_len, 1_u32));
      let Ok(mut cur_pos1) = pix_round(original_center);
      let error1 = i32::wrapping_sub(original_center, i32::wrapping_sub(cur_pos1, u_off)).abs();
      let error2 = i32::wrapping_sub(original_center, i32::wrapping_add(cur_pos1, d_off)).abs();

      match LowerBound::from(error1 < error2) {
        LowerBound::Below => {
          cur_pos1 = i32::wrapping_sub(cur_pos1, u_off);
        }
        LowerBound::NotBelow => {
          cur_pos1 = i32::wrapping_add(cur_pos1, d_off);
        }
      }

      let edge_pos_2 = i32::wrapping_sub(cur_pos1, i32::wrapping_div(cur_len, 2));
      let first_edge_target = edges.font_record_mut(edge_ix)?;
      first_edge_target.pos = edge_pos_2;
      let second_edge_target = edges.font_record_mut(edge2_ix)?;
      second_edge_target.pos = i32::wrapping_add(edge_pos_2, cur_len);
    }
    LowerBound::NotBelow => {
      let first_edge_target = edges.font_record_mut(edge_ix)?;
      first_edge_target.pos = {
        let Ok(explicit_value) = pix_round(edge.opos);
        explicit_value
      };
    }
  }

  let first_edge_flags = edges.font_record_mut(edge_ix)?;
  first_edge_flags.flags |= TopoFlags::DONE;

  match recorder.as_mut() {
    Some(recorder_5) => {
      let Ok(()) = recorder_5.record_edge(
        axis.dim,
        EdgeAction::Anchor,
        crate::outline::autohint::recorder::EdgeIndices {
          edge_ix,
          edge2_ix: Some(edge2_ix),
          edge3_ix: None,
          lower_bound_ix: None,
          upper_bound_ix: None,
        },
        None,
      );
    }
    None => {}
  }

  let Ok(()) = align_linked_edge(
    axis,
    metrics,
    group,
    scale,
    self::AlignLinkedEdgeArguments {
      base_edge_ix: edge_ix,
      stem_edge_ix: edge2_ix,
    },
    recorder,
  );

  Ok(())
}

fn align_first_stem_u_off(cur_len: i32) -> Result<(i32, i32), Never> {
  Ok(match Maximum::from(cur_len <= 64) {
    Maximum::Within => (32, 32),
    Maximum::Outside => (38, 26),
  })
}

fn position_between_edges(
  axis: &mut Axis,
  AnchoredEdge {
    edge_ix,
    anchor_ix: anchor_ix_2,
  }: AnchoredEdge,
  edge_opos: i32,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), console_core_font_reading::ReadError> {
  let edges = axis.edges.as_mut_slice();
  let Ok(find_bounding_completed_edges_2) = find_bounding_completed_edges(edges, edge_ix);
  let [before_ix, after_ix] = find_bounding_completed_edges_2;

  match before_ix.zip(after_ix) {
    Some((before_ix_2, after_ix_2)) => {
      let before = edges.font_record(before_ix_2)?;
      let after = edges.font_record(after_ix_2)?;
      let Ok(new_pos) = position_between_edges_for_after_ix(edge_opos, before, after);
      let first_edge_target = edges.font_record_mut(edge_ix)?;
      first_edge_target.pos = new_pos;

      match recorder.as_mut() {
        Some(recorder_3) => {
          let Ok(latin_remaining_bounds_3) = latin_remaining_bounds(edges, edge_ix);
          let [lower_bound_ix, upper_bound_ix] = latin_remaining_bounds_3;
          let Ok(()) = recorder_3.record_edge(
            axis.dim,
            EdgeAction::SerifLink1,
            crate::outline::autohint::recorder::EdgeIndices {
              edge_ix,
              edge2_ix: Some(before_ix_2),
              edge3_ix: Some(after_ix_2),
              lower_bound_ix,
              upper_bound_ix,
            },
            None,
          );
        }
        None => {}
      }
    }
    None => {
      let anchor = edges.font_record(anchor_ix_2)?;
      let new_pos = i32::wrapping_add(
        anchor.pos,
        i32::wrapping_add(i32::wrapping_sub(edge_opos, anchor.opos), 16) & !31,
      );
      let first_edge_target = edges.font_record_mut(edge_ix)?;
      first_edge_target.pos = new_pos;

      match recorder.as_mut() {
        Some(recorder_4) => {
          let Ok(latin_remaining_bounds_4) = latin_remaining_bounds(edges, edge_ix);
          let [lower_bound_ix, upper_bound_ix] = latin_remaining_bounds_4;
          let Ok(()) = recorder_4.record_edge(
            axis.dim,
            EdgeAction::SerifLink2,
            crate::outline::autohint::recorder::EdgeIndices {
              edge_ix,
              edge2_ix: None,
              edge3_ix: None,
              lower_bound_ix,
              upper_bound_ix,
            },
            None,
          );
        }
        None => {}
      }
    }
  }

  Ok(())
}

fn position_between_edges_for_after_ix(
  edge_opos: i32,
  before: &Edge,
  after: &Edge,
) -> Result<i32, Never> {
  Ok(match Equality::from(after.opos == before.opos) {
    Equality::Equal => before.pos,
    Equality::Unequal => i32::wrapping_add(before.pos, {
      let Ok(explicit_value) = fixed_mul_div(crate::arguments::FixedScale {
        value: i32::wrapping_sub(edge_opos, before.opos),
        multiplier: i32::wrapping_sub(after.pos, before.pos),
        divisor: i32::wrapping_sub(after.opos, before.opos),
      });
      explicit_value
    }),
  })
}

struct AnchoredEdge {
  edge_ix: u64,
  anchor_ix: u64,
}

fn align_remaining_latin_edges(
  axis: &mut Axis,
  hint_direction: HintDirection,
  mut anchor_ix: Option<u64>,
  mut recorder: Option<&mut HintsRecorder>,
) -> Result<(), Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.edges.len());

  for edge_ix in 0..fixed_index {
    let (edge_flags, edge_opos, edge_serif_ix, delta) = {
      let edges = axis.edges.as_slice();
      let edge = match edges.font_record(edge_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      let Ok(edge_serif) = edge.serif(edges);
      let Ok(delta) = prepare_edge_ix(edge, edge_serif);
      (edge.flags, edge.opos, edge.serif_ix, delta)
    };

    let Ok(contains) = edge_flags.contains(TopoFlags::DONE);

    match contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    match (LowerBound::from(delta < 80), anchor_ix) {
      (LowerBound::Below, _) => {
        let serif_ix = {
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(match edge_serif_ix {
              Some(index) => index,
              None => continue,
            });
          migrated_value
        };
        let Ok(()) = align_serif_edge(
          axis,
          self::AlignSerifEdgeArguments {
            base_edge_ix: serif_ix,
            serif_edge_ix: edge_ix,
          },
        );

        match recorder.as_mut() {
          Some(recorder_2) => {
            let edges = axis.edges.as_slice();
            let Ok(latin_remaining_bounds_2) = latin_remaining_bounds(edges, edge_ix);
            let [lower_bound_ix, upper_bound_ix] = latin_remaining_bounds_2;
            let Ok(()) = recorder_2.record_edge(
              axis.dim,
              EdgeAction::Serif,
              crate::outline::autohint::recorder::EdgeIndices {
                edge_ix,
                edge2_ix: Some(serif_ix),
                edge3_ix: None,
                lower_bound_ix,
                upper_bound_ix,
              },
              None,
            );
          }
          None => {}
        }
      }

      (LowerBound::NotBelow, Some(anchor_ix_2)) => {
        match position_between_edges(
          axis,
          AnchoredEdge {
            edge_ix,
            anchor_ix: anchor_ix_2,
          },
          edge_opos,
          recorder.as_deref_mut(),
        ) {
          Ok(()) => {}
          Err(_out_of_bounds) => return Ok(()),
        }
      }
      (LowerBound::NotBelow, None) => {
        anchor_ix = Some(edge_ix);
        let edges = axis.edges.as_mut_slice();
        let Ok(new_pos) = pix_round(edge_opos);
        match edges.font_record_mut(edge_ix) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        }
        .pos = new_pos;

        match recorder.as_mut() {
          Some(recorder_5) => {
            let Ok(latin_remaining_bounds_5) = latin_remaining_bounds(edges, edge_ix);
            let [lower_bound_ix, upper_bound_ix] = latin_remaining_bounds_5;
            let Ok(()) = recorder_5.record_edge(
              axis.dim,
              EdgeAction::SerifAnchor,
              crate::outline::autohint::recorder::EdgeIndices {
                edge_ix,
                edge2_ix: None,
                edge3_ix: None,
                lower_bound_ix,
                upper_bound_ix,
              },
              None,
            );
          }
          None => {}
        }
      }
    }

    let edges = &mut axis.edges;
    match edges.font_record_mut(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    }
    .flags |= TopoFlags::DONE;
    let Ok(_link_adjustment) = adjust_link(
      edges,
      axis.dim,
      edge_ix,
      LinkDir::Prev,
      hint_direction,
      recorder.as_deref_mut(),
    );
    let Ok(_link_adjustment) = adjust_link(
      edges,
      axis.dim,
      edge_ix,
      LinkDir::Next,
      hint_direction,
      recorder.as_deref_mut(),
    );
  }

  Ok(())
}

fn prepare_edge_ix(edge: &Edge, edge_serif: Option<&Edge>) -> Result<i32, Never> {
  Ok(
    match edge_serif.map(|serif| i32::wrapping_sub(serif.opos, edge.opos).abs()) {
      Some(present) => present,
      None => 1000,
    },
  )
}

fn align_remaining_cjk_edges(axis: &mut Axis, mut serif_count: u64) -> Result<(), Never> {
  let Ok(fixed_index) = console_core_number_conversion::fixed_index(axis.edges.len());

  for edge_ix in 0..fixed_index {
    let edge = match axis.edges.font_record_mut(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    let Ok(contains) = edge.flags.contains(TopoFlags::DONE);

    match contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    match edge.serif_ix.map(|ix| {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(ix);
      migrated_value
    }) {
      Some(serif_ix) => {
        edge.flags |= TopoFlags::DONE;
        let Ok(()) = align_serif_edge(
          axis,
          self::AlignSerifEdgeArguments {
            base_edge_ix: serif_ix,
            serif_edge_ix: edge_ix,
          },
        );
        serif_count = serif_count.within_limits_subtract(1);
      }
      None => {}
    }
  }

  match serif_count {
    0 => return Ok(()),
    _ => {}
  }

  let Ok(edge_ix_limit) = console_core_number_conversion::fixed_index(axis.edges.len());

  for edge_ix in 0..edge_ix_limit {
    let edges = axis.edges.as_mut_slice();
    let edge = match edges.font_record(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };

    let Ok(contains) = edge.flags.contains(TopoFlags::DONE);

    match contains {
      Membership::Included => continue,
      Membership::Excluded => {}
    }

    let Ok(find_bounding_completed_edges_3) = find_bounding_completed_edges(edges, edge_ix);
    let [before_ix, after_ix] = find_bounding_completed_edges_3;

    match (before_ix, after_ix) {
      (Some(before_ix_3), None) => {
        let Ok(()) = align_serif_edge(
          axis,
          self::AlignSerifEdgeArguments {
            base_edge_ix: before_ix_3,
            serif_edge_ix: edge_ix,
          },
        );
      }
      (None, Some(after_ix_3)) => {
        let Ok(()) = align_serif_edge(
          axis,
          self::AlignSerifEdgeArguments {
            base_edge_ix: after_ix_3,
            serif_edge_ix: edge_ix,
          },
        );
      }
      (Some(before_ix_4), Some(after_ix_4)) => {
        let before = *match edges.font_record(before_ix_4) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };
        let after = *match edges.font_record(after_ix_4) {
          Ok(element) => element,
          Err(_out_of_bounds) => return Ok(()),
        };

        let Ok(pos) = prepare_after_ix(edge, before, after);

        match edges.font_record_mut(edge_ix) {
          Ok(element) => element.pos = pos,
          Err(_out_of_bounds) => return Ok(()),
        }
      }
      _ => {}
    }
  }

  Ok(())
}

fn prepare_after_ix(edge: &Edge, before: Edge, after: Edge) -> Result<i32, Never> {
  Ok(match Equality::from(after.fpos == before.fpos) {
    Equality::Equal => before.pos,
    Equality::Unequal => {
      let Ok(offset) = fixed_mul_div(crate::arguments::FixedScale {
        value: i32::from(edge.fpos).wrapping_sub(i32::from(before.fpos)),
        multiplier: after.pos.wrapping_sub(before.pos),
        divisor: i32::from(after.fpos).wrapping_sub(i32::from(before.fpos)),
      });
      before.pos.wrapping_add(offset)
    }
  })
}

fn latin_stem_distance(
  scale: &Scale,
  StemWidthArguments { width, base_delta }: StemWidthArguments,
  mut dist: i32,
) -> Result<i32, Never> {
  match LowerBound::from(dist < 192) {
    LowerBound::Below => {
      return latin_stem_distance_dist(dist);
    }
    LowerBound::NotBelow => {}
  }

  let mut new_base_delta = 0;

  match (width.signum(), base_delta.signum()) {
    (1, 1) | (-1, -1) => match LowerBound::from(scale.size.0 < 10.0) {
      LowerBound::Below => {
        new_base_delta = base_delta;
      }
      LowerBound::NotBelow => match LowerBound::from(scale.size.0 < 30.0) {
        LowerBound::Below => {
          let Ok(toward_zero_i32_2) =
            console_core_number_conversion::toward_zero_i32(f64::from(30.0 - scale.size.0));
          new_base_delta =
            i32::wrapping_div(i32::wrapping_mul(base_delta, toward_zero_i32_2), 20);
        }
        LowerBound::NotBelow => {}
      },
    },
    _ => {}
  }

  dist = i32::wrapping_add(i32::wrapping_sub(dist, new_base_delta.abs()), 32) & !63;
  Ok(dist)
}

fn latin_stem_distance_dist(dist: i32) -> Result<i32, Never> {
  Ok(match dist & 63 {
    10..32 => (dist & -64).wrapping_add(10),
    32..54 => (dist & -64).wrapping_add(54),
    _ => dist,
  })
}

fn snapped_stem_distance(
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  orientation: crate::explicit_answers::Orientation,
  original_dist: i32,
) -> Result<i32, Never> {
  let Ok(dist) = snap_width(&metrics.widths, original_dist);

  match orientation {
    crate::explicit_answers::Orientation::Vertical => {
      return round_vertical_stem(dist);
    }
    crate::explicit_answers::Orientation::Horizontal => {}
  }

  let Ok(mono) = scale.flags.contains(ScaleFlags::MONO);

  match mono {
    Membership::Included => {
      return round_monochrome_stem(dist);
    }
    Membership::Excluded => {}
  }

  match dist {
    ..48 => return Ok(dist.wrapping_add(64).wrapping_shr(1)),
    128.. => return Ok(dist.wrapping_add(32) & !63),
    _ => {}
  }

  let rounded = dist.wrapping_add(22) & !63;
  let delta = rounded.wrapping_sub(original_dist).abs();

  match (group, delta) {
    (ScriptGroup::Default, 16..) => preserve_stem_width(original_dist),
    _ => Ok(rounded),
  }
}

fn round_vertical_stem(dist: i32) -> Result<i32, Never> {
  Ok(match dist {
    ..64 => 64,
    _ => dist.wrapping_add(16) & !63,
  })
}

fn round_monochrome_stem(dist: i32) -> Result<i32, Never> {
  Ok(match dist {
    ..64 => 64,
    _ => dist.wrapping_add(32) & !63,
  })
}

fn preserve_stem_width(original_dist: i32) -> Result<i32, Never> {
  Ok(match original_dist {
    ..48 => original_dist.wrapping_add(64).wrapping_shr(1),
    _ => original_dist,
  })
}

fn unsnapped_stem_width(
  metrics: &ScaledAxisMetrics,
  group: ScriptGroup,
  scale: &Scale,
  StemWidthArguments { width, base_delta }: StemWidthArguments,
  base_flags: TopoFlags,
  stem_flags: TopoFlags,
) -> Result<i32, Never> {
  let is_vertical = metrics.dim == Dimension::Vertical;
  let Ok(sign) = stem_width_sign(width);
  let mut dist = width.abs();

  match Equality::from(group == ScriptGroup::Default) {
    Equality::Equal => {
      let Ok(serif) = stem_flags.contains(TopoFlags::SERIF);

      match (serif, is_vertical, dist) {
        (Membership::Included, true, ..192) => return Ok(dist.wrapping_mul(sign)),
        _ => {}
      }

      let Ok(round) = base_flags.contains(TopoFlags::ROUND);
      let Ok(()) = unsnapped_stem_width_dist(&mut dist, round);
    }
    Equality::Unequal => {}
  }

  match metrics.widths.first() {
    Some(first_width) => {
      let min_width = first_width.scaled;
      let delta = dist.wrapping_sub(min_width).abs();

      match LowerBound::from(delta < 40) {
        LowerBound::Below => return Ok(min_width.max(48).wrapping_mul(sign)),
        LowerBound::NotBelow => {}
      }

      match Equality::from(group == ScriptGroup::Default) {
        Equality::Equal => {
          let Ok(adjusted) =
            latin_stem_distance(scale, StemWidthArguments { width, base_delta }, dist);
          dist = adjusted;
        }
        Equality::Unequal => {}
      }
    }
    None => {}
  }

  match Equality::from(group == ScriptGroup::Default) {
    Equality::Equal => {}
    Equality::Unequal => {
      dist = match dist {
        ..54 => dist.wrapping_add(54_i32.wrapping_sub(dist).wrapping_div(2)),
        54..192 => {
          let Ok(selected_dist) = unsnapped_stem_width_wrapping_add(dist);
          selected_dist
        }
        _ => dist,
      };
    }
  }

  Ok(i32::wrapping_mul(dist, sign))
}

fn unsnapped_stem_width_dist(dist: &mut i32, round: Membership) -> Result<(), Never> {
  *dist = match (round, *dist) {
    (Membership::Included, ..80) => 64,
    (Membership::Excluded, ..56) => 56,
    _ => *dist,
  };
  Ok(())
}

fn unsnapped_stem_width_wrapping_add(dist: i32) -> Result<i32, Never> {
  Ok(match dist & 63 {
    10..22 => (dist & -64).wrapping_add(10),
    42..54 => (dist & -64).wrapping_add(54),
    _ => dist,
  })
}

fn finish_cjk_stem(
  axis_2: &mut Axis,
  StemEdges { edge_ix, edge2_ix }: StemEdges,
  adjust: Flag,
  order: LowerBound,
  (cur_pos1, cur_len): (i32, i32),
  mut delta: i32,
) -> Result<i32, Never> {
  const MAX_DELTA_ABS: i32 = 14;

  match adjust {
    Flag::Clear => {
      delta = delta.clamp((MAX_DELTA_ABS).wrapping_neg(), MAX_DELTA_ABS);
    }
    Flag::Set => {}
  }

  let adjustment = i32::wrapping_add(cur_pos1, delta);

  let (left, right) = match order {
    LowerBound::Below => (edge_ix, edge2_ix),
    LowerBound::NotBelow => (edge2_ix, edge_ix),
  };

  for (ix, pos) in [
    (left, adjustment),
    (right, adjustment.wrapping_add(cur_len)),
  ] {
    let Ok(position) = console_core_number_conversion::index(ix);

    match axis_2.edges.get_mut(position) {
      Some(target) => target.pos = pos,
      None => return Ok(0),
    }
  }

  Ok(delta)
}

#[cfg(test)]
mod tests {
  use super::{
    super::super::{
      metrics,
      outline::Outline,
      shape::{Shaper, ShaperMode},
      style, topo,
    },
    *,
  };
  use crate::{MetadataProvider, attribute::Style};
  use console_core_font_reading::{FontRef, TableProvider, types::GlyphId};

  #[test]
  fn edge_hinting_default() -> Result<(), crate::outline::error::DrawError> {
    let expected_h_edges = [
      (0, TopoFlags::DONE | TopoFlags::ROUND),
      (133, TopoFlags::DONE),
      (187, TopoFlags::DONE),
      (192, TopoFlags::DONE | TopoFlags::ROUND),
    ];
    let expected_v_edges = [
      (-256, TopoFlags::DONE),
      (463, TopoFlags::DONE),
      (576, TopoFlags::DONE | TopoFlags::ROUND | TopoFlags::SERIF),
      (633, TopoFlags::DONE),
    ];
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
  fn edge_hinting_cjk() -> Result<(), crate::outline::error::DrawError> {
    let expected_h_edges = [
      (128, TopoFlags::DONE),
      (193, TopoFlags::DONE),
      (473, TopoFlags::NORMAL),
      (594, TopoFlags::NORMAL),
      (704, TopoFlags::DONE),
      (673, TopoFlags::DONE),
      (767, TopoFlags::DONE),
      (832, TopoFlags::DONE),
      (896, TopoFlags::DONE),
    ];
    let expected_v_edges = [
      (-64, TopoFlags::DONE | TopoFlags::ROUND),
      (15, TopoFlags::ROUND),
      (142, TopoFlags::ROUND),
      (546, TopoFlags::DONE),
      (624, TopoFlags::DONE),
      (576, TopoFlags::DONE),
      (720, TopoFlags::DONE),
      (768, TopoFlags::DONE),
      (799, TopoFlags::ROUND),
    ];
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
    class_2: &'static style::StyleClass,
    expected_h_edges: &[(i32, TopoFlags)],
    expected_v_edges: &[(i32, TopoFlags)],
  ) -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(font_data)?;
    let Ok(shaper) = Shaper::new(&font, ShaperMode::Nominal);
    let Ok(unscaled_metrics) =
      metrics::compute_unscaled_style_metrics(&shaper, &[], class_2, Default::default());
    let head = font.head()?;
    let Ok(units) = head.units_per_em();
    let Ok(scale) = metrics::Scale::new(
      crate::instance::PixelsPerEm(16.0),
      i32::from(units),
      Style::Normal,
      Default::default(),
      class_2.script.group,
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

    let [across, up] = &scaled_metrics.axes;
    let group = class_2.script.group;
    let direction = HintDirection::from(class_2.script.hint_top_to_bottom);

    for ((axis, scaled), unscaled) in axes
      .iter_mut()
      .zip(&scaled_metrics.axes)
      .zip(&unscaled_metrics.axes)
    {
      let Ok(()) =
        super::super::link_outline_segments(&mut outline, axis, scaled, unscaled, group);
      let Ok(()) = topo::compute_edges(axis, across, direction, up.scale, group);

      let Ok(()) = check_unscaled(scale, group, axis, scaled, unscaled);

      let Ok(()) = hint_edges(axis, scaled, group, &scale, direction, None);
    }

    let [horizontal, vertical] = &axes;
    let h_edges = horizontal
      .edges
      .iter()
      .map(|edge| (edge.pos, edge.flags))
      .collect::<Vec<_>>();
    let v_edges = vertical
      .edges
      .iter()
      .map(|edge| (edge.pos, edge.flags))
      .collect::<Vec<_>>();
    assert_eq!(h_edges, expected_h_edges);
    assert_eq!(v_edges, expected_v_edges);

    Ok(())
  }

  fn check_unscaled(
    scale: Scale,
    group: ScriptGroup,
    axis: &mut Axis,
    scaled: &ScaledAxisMetrics,
    unscaled: &crate::outline::autohint::metrics::UnscaledAxisMetrics,
  ) -> Result<(), Never> {
    match Equality::from(axis.dim == Dimension::Vertical) {
      Equality::Equal => {
        let Ok(()) =
          topo::compute_blue_edges(axis, &scale, &unscaled.blues, &scaled.blues, group);
      }
      Equality::Unequal => {}
    }

    Ok(())
  }
}
