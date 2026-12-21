use crate::outline::autohint::topo::{BlueProvenance, Dimension};
use alloc::vec::Vec;

#[doc = " Hinting action for a point."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PointAction {
  IpBefore,
  IpAfter,
  IpOn,
  IpBetween,
}

#[doc = " Hinting action for an edge."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum EdgeAction {
  Blue,
  BlueAnchor,
  Anchor,
  Adjust,
  Link,
  Stem,
  Serif,
  SerifAnchor,
  SerifLink1,
  SerifLink2,
  Bound,
}

#[doc = " Hinting information for a point."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct PointHint {
  pub action: PointAction,
  pub dimension: Dimension,
  pub point_index: u16,
  pub edge_index: Option<u16>,
  pub edge2_index: Option<u16>,
}

#[doc = " Hinting information for an edge."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct EdgeHint {
  pub action: EdgeAction,
  pub dimension: Dimension,
  pub edge_index: u16,
  pub edge2_index: Option<u16>,
  pub edge3_index: Option<u16>,
  pub lower_bound_index: Option<u16>,
  pub upper_bound_index: Option<u16>,
  pub blue: Option<BlueProvenance>,
}

#[doc = " Hinting action for a point or an edge."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum HintAction {
  Point(PointHint),
  Edge(EdgeHint),
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct HintsRecorder {
  pub actions: Vec<HintAction>,
}

pub(super) struct EdgeIndices {
  pub(super) edge_ix: u64,
  pub(super) edge2_ix: Option<u64>,
  pub(super) edge3_ix: Option<u64>,
  pub(super) lower_bound_ix: Option<u64>,
  pub(super) upper_bound_ix: Option<u64>,
}

impl HintsRecorder {
  pub fn record_ip_before(
    &mut self,
    dim: Dimension,
    point_ix: u64,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.actions.push(HintAction::Point(PointHint {
      action: PointAction::IpBefore,
      dimension: dim,
      point_index: ({
        let Ok(explicit_value) = narrow(point_ix);
        explicit_value
      }),
      edge_index: None,
      edge2_index: None,
    }));

    Ok(())
  }

  pub fn record_ip_after(
    &mut self,
    dim: Dimension,
    point_ix: u64,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.actions.push(HintAction::Point(PointHint {
      action: PointAction::IpAfter,
      dimension: dim,
      point_index: ({
        let Ok(explicit_value) = narrow(point_ix);
        explicit_value
      }),
      edge_index: None,
      edge2_index: None,
    }));

    Ok(())
  }

  pub fn record_ip_on(
    &mut self,
    dim: Dimension,
    crate::arguments::EdgeReference { point_ix, edge_ix }: crate::arguments::EdgeReference,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.actions.push(HintAction::Point(PointHint {
      action: PointAction::IpOn,
      dimension: dim,
      point_index: ({
        let Ok(explicit_value) = narrow(point_ix);
        explicit_value
      }),
      edge_index: Some({
        let Ok(explicit_value) = narrow(edge_ix);
        explicit_value
      }),
      edge2_index: None,
    }));

    Ok(())
  }

  pub fn record_ip_between(
    &mut self,
    dim: Dimension,
    crate::arguments::EdgeInterval {
      point_ix,
      before_edge_ix,
      after_edge_ix,
    }: crate::arguments::EdgeInterval,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.actions.push(HintAction::Point(PointHint {
      action: PointAction::IpBetween,
      dimension: dim,
      point_index: ({
        let Ok(explicit_value) = narrow(point_ix);
        explicit_value
      }),
      edge_index: Some({
        let Ok(explicit_value) = narrow(before_edge_ix);
        explicit_value
      }),
      edge2_index: Some({
        let Ok(explicit_value) = narrow(after_edge_ix);
        explicit_value
      }),
    }));

    Ok(())
  }

  pub fn record_edge(
    &mut self,
    dim: Dimension,
    action: EdgeAction,
    EdgeIndices {
      edge_ix,
      edge2_ix,
      edge3_ix,
      lower_bound_ix,
      upper_bound_ix,
    }: EdgeIndices,
    blue: Option<BlueProvenance>,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.actions.push(HintAction::Edge(EdgeHint {
      action,
      dimension: dim,
      edge_index: ({
        let Ok(explicit_value) = narrow(edge_ix);
        explicit_value
      }),
      edge2_index: edge2_ix.map(|explicit_argument_0| {
        let Ok(explicit_value) = narrow(explicit_argument_0);
        explicit_value
      }),
      edge3_index: edge3_ix.map(|explicit_argument_0| {
        let Ok(explicit_value) = narrow(explicit_argument_0);
        explicit_value
      }),
      lower_bound_index: lower_bound_ix.map(|explicit_argument_0| {
        let Ok(explicit_value) = narrow(explicit_argument_0);
        explicit_value
      }),
      upper_bound_index: upper_bound_ix.map(|explicit_argument_0| {
        let Ok(explicit_value) = narrow(explicit_argument_0);
        explicit_value
      }),
      blue,
    }));

    Ok(())
  }
}

#[must_use]
fn narrow(ix: u64) -> core::result::Result<u16, console_core_never::Never> {
  console_core_number_conversion::fitted::<_, u16>(ix)
}
