//! Topology analysis of segments and edges.

use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use alloc::vec::Vec;
mod edges;
mod segments;

use super::{
  metrics::ScaledWidth,
  outline::{Direction, Orientation, Point},
};

pub(crate) use edges::{compute_blue_edges, compute_edges};
pub(crate) use segments::{compute_segments, link_segments};

#[doc = " Source for an alignment zone."]
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct BlueProvenance {
  #[doc = " Index of the blue in the associated metrics."]
  pub index: u16,
  #[doc = " Was the blue an overshoot?"]
  pub is_shoot: bool,
}

#[doc = " The dimension of an axis."]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub enum Dimension {
  #[doc = " Metrics and geometry in the horizontal direction."]
  #[default]
  Horizontal,
  #[doc = " Metrics and geometry in the vertical direction."]
  Vertical,
}

#[doc = " Segments and edges for one dimension of an outline."]
#[doc = ""]
#[derive(Clone, Default, Debug)]
pub struct Axis {
  #[doc = " Either horizontal or vertical."]
  pub(crate) dim: Dimension,
  #[doc = " Depends on dimension and outline orientation."]
  pub(crate) major_dir: Direction,
  #[doc = " Collection of segments for the axis."]
  pub(crate) segments: Vec<Segment>,
  #[doc = " Collection of edges for the axis."]
  pub(crate) edges: Vec<Edge>,
}

impl Axis {
  #[doc = " Returns the dimension of the axis."]
  #[must_use]
  pub fn dimension(&self) -> Result<Dimension, Never> {
    Ok(self.dim)
  }

  #[doc = " Returns the dominant direction, depending on dimension and the"]
  #[doc = " orientation of the outline."]
  #[must_use]
  pub fn major_direction(&self) -> Result<Direction, Never> {
    Ok(self.major_dir)
  }

  #[doc = " Returns the collection of computed segments."]
  #[must_use]
  pub fn segments(&self) -> Result<&[Segment], Never> {
    Ok(self.segments.as_slice())
  }

  #[doc = " Returns the collection of computed edges."]
  #[must_use]
  pub fn edges(&self) -> Result<&[Edge], Never> {
    Ok(self.edges.as_slice())
  }
}

impl Axis {
  #[cfg(test)]
  #[must_use]
  pub(crate) fn new(dim: Dimension, orientation: Option<Orientation>) -> Result<Self, Never> {
    let mut axis = Self::default();
    let Ok(()) = axis.reset(dim, orientation);

    Ok(axis)
  }

  pub(crate) fn reset(
    &mut self,
    dim: Dimension,
    orientation: Option<Orientation>,
  ) -> Result<(), Never> {
    self.dim = dim;
    self.major_dir = match (dim, orientation) {
      (Dimension::Horizontal, Some(Orientation::Clockwise)) => Direction::Down,
      (Dimension::Vertical, Some(Orientation::Clockwise)) => Direction::Right,
      (Dimension::Horizontal, _) => Direction::Up,
      (Dimension::Vertical, _) => Direction::Left,
    };
    self.segments.clear();
    self.edges.clear();

    Ok(())
  }

  #[doc = " Inserts the given edge into the sorted edge list."]
  #[doc = ""]
  #[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/57617782464411201ce7bbc93b086c1b4d7d84a5/src/autofit/afhints.c#L197>"]
  pub(crate) fn insert_edge(
    &mut self,
    edge: Edge,
    hint_direction: crate::explicit_answers::HintDirection,
  ) -> Result<(), Never> {
    let top_to_bottom_hinting = matches!(
      hint_direction,
      crate::explicit_answers::HintDirection::Descending
    );

    self.edges.push(edge);
    let edges = self.edges.as_mut_slice();

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(edges.len());

    match console_core_computer_concepts::Equality::from(fixed_index == 1) {
      console_core_computer_concepts::Equality::Equal => return Ok(()),
      console_core_computer_concepts::Equality::Unequal => {}
    }

    let mut ix = {
      let Ok(length) = console_core_number_conversion::fixed_index(edges.len());
      length
    }
    .wrapping_sub(1);

    for _ in (::core::ops::Range { start: 0, end: ix }).rev() {
      let prev_ix = ix.wrapping_sub(1);
      let prev_fpos = match edges.font_record(prev_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      }
      .fpos;

      match crate::explicit_answers::Alternatives::from(
        (top_to_bottom_hinting && prev_fpos > edge.fpos)
          || (!top_to_bottom_hinting && prev_fpos < edge.fpos),
      ) {
        crate::explicit_answers::Alternatives::Any => break,
        crate::explicit_answers::Alternatives::None => {}
      }

      match crate::explicit_answers::Requirements::from(
        prev_fpos == edge.fpos && edge.dir == self.major_dir,
      ) {
        crate::explicit_answers::Requirements::Met => break,
        crate::explicit_answers::Requirements::Unmet => {}
      }

      let prev_edge = *match edges.font_record(prev_ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      };
      *match edges.font_record_mut(ix) {
        Ok(element) => element,
        Err(_out_of_bounds) => return Ok(()),
      } = prev_edge;
      ix = (::core::num::Wrapping(ix) - ::core::num::Wrapping(1)).0;
    }

    *match edges.font_record_mut(ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    } = edge;

    Ok(())
  }

  #[doc = " Links the given segment and edge."]
  pub(crate) fn append_segment_to_edge(
    &mut self,
    crate::arguments::SegmentLink {
      segment_ix,
      edge_ix,
    }: crate::arguments::SegmentLink,
  ) -> Result<(), Never> {
    let edge = match self.edges.font_record_mut(edge_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    let first_ix = edge.first_ix;
    let last_ix = edge.last_ix;
    edge.last_ix = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
      migrated_value
    };
    let segment = match self.segments.font_record_mut(segment_ix) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    };
    segment.edge_next_ix = Some(first_ix);
    match self.segments.font_record_mut(u64::from(last_ix)) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(()),
    }
    .edge_next_ix = Some({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(segment_ix);
      migrated_value
    });

    Ok(())
  }
}

#[doc = " Flags that define the properties of segments and edges."]
#[doc = ""]
#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
pub struct TopoFlags(pub(crate) u8);

impl TopoFlags {
  #[doc = " Regular segment or edge."]
  pub const NORMAL: Self = Self(0);
  #[doc = " Segment or edge has rounded geometry."]
  pub const ROUND: Self = Self(1);
  #[doc = " Segment or edge represents a serif."]
  pub const SERIF: Self = Self(2);
  #[doc = " Segment or edge has been successfully processed."]
  pub const DONE: Self = Self(4);
  #[doc = " Segment or edge aligns to a neutral blue zone."]
  pub const NEUTRAL: Self = Self(8);
}

impl TopoFlags {
  #[doc = " Creates new flags, truncating the given bits to valid values."]
  #[must_use]
  pub const fn from_bits_truncate(bits: u8) -> Result<Self, Never> {
    Ok(Self(bits & 0b1111))
  }

  #[doc = " Returns the underlying flag bits."]
  #[must_use]
  pub const fn to_bits(self) -> Result<u8, Never> {
    Ok(self.0)
  }

  #[doc = " Returns true if `self` contains all flags in `other`."]
  #[must_use]
  pub const fn contains(self, other: Self) -> Result<crate::explicit_answers::Membership, Never> {
    Ok(match other.0 & !self.0 {
      0 => crate::explicit_answers::Membership::Included,
      _ => crate::explicit_answers::Membership::Excluded,
    })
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

impl core::ops::Not for TopoFlags {
  type Output = Self;

  fn not(self) -> Self::Output {
    Self(!self.0)
  }
}

impl core::ops::BitOr for TopoFlags {
  type Output = Self;

  fn bitor(self, rhs: Self) -> Self::Output {
    Self(self.0 | rhs.0)
  }
}

impl core::ops::BitOrAssign for TopoFlags {
  fn bitor_assign(&mut self, rhs: Self) {
    self.0 |= rhs.0;
  }
}

impl core::ops::BitAnd for TopoFlags {
  type Output = Self;

  fn bitand(self, rhs: Self) -> Self::Output {
    Self(self.0 & rhs.0)
  }
}

impl core::ops::BitAndAssign for TopoFlags {
  fn bitand_assign(&mut self, rhs: Self) {
    self.0 &= rhs.0;
  }
}

#[doc = " Sequence of points with a single dominant direction."]
#[doc = ""]
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Segment {
  #[doc = " Flags describing the properties of the segment."]
  pub(crate) flags: TopoFlags,
  #[doc = " Dominant direction of the segment."]
  pub(crate) dir: Direction,
  #[doc = " Position of the segment."]
  pub(crate) pos: i16,
  #[doc = " Deviation from segment position."]
  pub(crate) delta: i16,
  #[doc = " Minimum coordinate of the segment."]
  pub(crate) min_coord: i16,
  #[doc = " Maximum coordinate of the segment."]
  pub(crate) max_coord: i16,
  #[doc = " Hinted segment height."]
  pub(crate) height: i16,
  #[doc = " Used during stem matching."]
  pub(crate) score: i32,
  #[doc = " Used during stem matching."]
  pub(crate) len: i32,
  #[doc = " Index of best candidate for a stem link."]
  pub(crate) link_ix: Option<u16>,
  #[doc = " Index of best candidate for a serif link."]
  pub(crate) serif_ix: Option<u16>,
  #[doc = " Index of first point in the outline."]
  pub(crate) first_ix: u16,
  #[doc = " Index of last point in the outline."]
  pub(crate) last_ix: u16,
  #[doc = " Index of edge that is associated with the segment."]
  pub(crate) edge_ix: Option<u16>,
  #[doc = " Index of next segment in edge's segment list."]
  pub(crate) edge_next_ix: Option<u16>,
}

impl Segment {
  #[doc = " Returns flags describing the properties of the segment."]
  #[must_use]
  pub fn flags(&self) -> Result<TopoFlags, Never> {
    Ok(self.flags)
  }

  #[doc = " Returns the dominant direction of the segment."]
  #[must_use]
  pub fn direction(&self) -> Result<Direction, Never> {
    Ok(self.dir)
  }

  #[doc = " Returns the computed position of the segment."]
  #[must_use]
  pub fn position(&self) -> Result<i16, Never> {
    Ok(self.pos)
  }

  #[doc = " Returns the deviation from the computed position."]
  #[must_use]
  pub fn delta(&self) -> Result<i16, Never> {
    Ok(self.delta)
  }

  #[doc = " Returns the minimum coordinate of the segment."]
  #[must_use]
  pub fn min_coord(&self) -> Result<i16, Never> {
    Ok(self.min_coord)
  }

  #[doc = " Returns the maximum coordinate of the segment."]
  #[must_use]
  pub fn max_coord(&self) -> Result<i16, Never> {
    Ok(self.max_coord)
  }

  #[doc = " Returns the hinted height of the segment."]
  #[must_use]
  pub fn height(&self) -> Result<i16, Never> {
    Ok(self.height)
  }

  #[doc = " Returns the computed score of the segment; used during stem matching."]
  #[must_use]
  pub fn score(&self) -> Result<i32, Never> {
    Ok(self.score)
  }

  #[doc = " Returns the computed length of the segment; used during stem matching."]
  #[must_use]
  pub fn length(&self) -> Result<i32, Never> {
    Ok(self.len)
  }

  #[doc = " Returns the index of the best candidate for a stem link."]
  #[must_use]
  pub fn link_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.link_ix)
  }

  #[doc = " Returns the index of the best candidate for a serif link."]
  #[must_use]
  pub fn serif_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.serif_ix)
  }

  #[doc = " Returns the indices of first and last points that define the segment."]
  #[must_use]
  pub fn point_indices(&self) -> Result<(u16, u16), Never> {
    Ok((self.first_ix, self.last_ix))
  }

  #[doc = " Returns the index of edge that is associated with the segment."]
  #[must_use]
  pub fn edge_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.edge_ix)
  }

  #[doc = " Returns the index of next segment in the associated edge's segment"]
  #[doc = " list."]
  #[must_use]
  pub fn next_in_edge_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.edge_next_ix)
  }
}

impl Segment {
  #[must_use]
  pub(crate) fn first(&self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.first_ix);

    Ok(migrated_value)
  }

  #[must_use]
  pub(crate) fn first_point<'a>(&self, points: &'a [Point]) -> Result<Option<&'a Point>, Never> {
    let Ok(first_self) = console_core_number_conversion::index({
      let Ok(explicit_value) = self.first();
      explicit_value
    });

    Ok(points.get(first_self))
  }

  #[must_use]
  pub(crate) fn last(&self) -> Result<u64, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(self.last_ix);

    Ok(migrated_value)
  }

  #[must_use]
  pub(crate) fn last_point<'a>(&self, points: &'a [Point]) -> Result<Option<&'a Point>, Never> {
    let Ok(last_self) = console_core_number_conversion::index({
      let Ok(explicit_value) = self.last();
      explicit_value
    });

    Ok(points.get(last_self))
  }

  #[must_use]
  pub(crate) fn edge<'a>(&self, edges: &'a [Edge]) -> Result<Option<&'a Edge>, Never> {
    linked(edges, self.edge_ix)
  }

  #[doc = " Returns the next segment in this segment's parent edge."]
  #[must_use]
  pub(crate) fn next_in_edge<'a>(
    &self,
    segments: &'a [Segment],
  ) -> Result<Option<&'a Segment>, Never> {
    linked(segments, self.edge_next_ix)
  }

  #[must_use]
  pub(crate) fn link<'a>(&self, segments: &'a [Segment]) -> Result<Option<&'a Segment>, Never> {
    linked(segments, self.link_ix)
  }
}

#[doc = " Sequence of segments used for grid-fitting."]
#[doc = ""]
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Edge {
  #[doc = " Original, unscaled position in font units."]
  pub(crate) fpos: i16,
  #[doc = " Original, scaled position."]
  pub(crate) opos: i32,
  #[doc = " Current position."]
  pub(crate) pos: i32,
  #[doc = " Edge flags."]
  pub(crate) flags: TopoFlags,
  #[doc = " Edge direction."]
  pub(crate) dir: Direction,
  #[doc = " Present if this is a blue edge."]
  pub(crate) blue_edge: Option<ScaledWidth>,
  #[doc = " Retains which blue zone was selected and whether the overshoot"]
  #[doc = " position won so recorders can reproduce CVT references later."]
  pub(crate) blue_provenance: Option<BlueProvenance>,
  #[doc = " Index of linked edge."]
  pub(crate) link_ix: Option<u16>,
  #[doc = " Index of primary edge for serif."]
  pub(crate) serif_ix: Option<u16>,
  #[doc = " Used to speed up edge interpolation."]
  pub(crate) scale: i32,
  #[doc = " Index of first segment in edge."]
  pub(crate) first_ix: u16,
  #[doc = " Index of last segment in edge."]
  pub(crate) last_ix: u16,
}

impl Edge {
  #[doc = " Returns the original unscaled position in font units."]
  #[must_use]
  pub fn original_position(&self) -> Result<i16, Never> {
    Ok(self.fpos)
  }

  #[doc = " Returns the original scaled position."]
  #[must_use]
  pub fn scaled_position(&self) -> Result<i32, Never> {
    Ok(self.opos)
  }

  #[doc = " Returns the hinted position."]
  #[must_use]
  pub fn position(&self) -> Result<i32, Never> {
    Ok(self.pos)
  }

  #[doc = " Returns flags that define the properties of the edge."]
  #[must_use]
  pub fn flags(&self) -> Result<TopoFlags, Never> {
    Ok(self.flags)
  }

  #[doc = " Returns the dominant direction of the edge."]
  #[must_use]
  pub fn direction(&self) -> Result<Direction, Never> {
    Ok(self.dir)
  }

  #[doc = " Returns the width of the captured blue zone."]
  #[must_use]
  pub fn blue_edge(&self) -> Result<Option<ScaledWidth>, Never> {
    Ok(self.blue_edge)
  }

  #[doc = " Returns which blue zone was selected and whether the overshoot"]
  #[doc = " position won so recorders can reproduce CVT references later."]
  #[must_use]
  pub fn blue_provenance(&self) -> Result<Option<BlueProvenance>, Never> {
    Ok(self.blue_provenance)
  }

  #[doc = " Returns the index of the linked edge."]
  #[must_use]
  pub fn link_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.link_ix)
  }

  #[doc = " Returns the index of the associated serif edge."]
  #[must_use]
  pub fn serif_index(&self) -> Result<Option<u16>, Never> {
    Ok(self.serif_ix)
  }

  #[doc = " Returns the computed scale factor of the edge."]
  #[must_use]
  pub fn scale(&self) -> Result<i32, Never> {
    Ok(self.scale)
  }

  #[doc = " Returns the indices of the first and last segments that define the"]
  #[doc = " edge."]
  #[doc = ""]
  #[doc = " Use [`Segment::next_in_edge_index`] to walk the segment list."]
  #[must_use]
  pub fn segment_indices(&self) -> Result<(u16, u16), Never> {
    Ok((self.first_ix, self.last_ix))
  }
}

impl Edge {
  #[must_use]
  pub(crate) fn link<'a>(&self, edges: &'a [Edge]) -> Result<Option<&'a Edge>, Never> {
    linked(edges, self.link_ix)
  }

  #[must_use]
  pub(crate) fn serif<'a>(&self, edges: &'a [Edge]) -> Result<Option<&'a Edge>, Never> {
    linked(edges, self.serif_ix)
  }
}

fn linked<T>(items: &[T], slot: Option<u16>) -> Result<Option<&T>, Never> {
  match slot {
    Some(raw) => {
      let Ok(index) = console_core_number_conversion::index(raw);
      Ok(items.get(index))
    }
    None => Ok(None),
  }
}
