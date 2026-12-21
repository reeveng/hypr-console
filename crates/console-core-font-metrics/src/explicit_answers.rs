//! Named outcomes at the crate's interfaces.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Application {
  Applied,
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisComparison {
  Same,
  Different,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomClass {
  Bottom,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cff2Class {
  Cff2,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CornerShape {
  Flat,
  Angled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurvePosition {
  OnCurve,
  OffCurve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultClass {
  Default,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigitClass {
  Digit,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectionRelation {
  Opposite,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphAssignment {
  Unassigned,
  Assigned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphRole {
  Other,
  Base,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintBit {
  Set,
  Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintCapture {
  Captured,
  Missed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintPreference {
  PreferInterpreter,
  PreferAutoHint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintReliance {
  Reliant,
  Independent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintRequirement {
  Required,
  Optional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insertion {
  Inserted,
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockState {
  Locked,
  Unlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LongClass {
  Long,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
  Included,
  Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeutralClass {
  Neutral,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
  Horizontal,
  Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
  Overlapping,
  Disjoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairClass {
  Pair,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairTopClass {
  PairTop,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
  Present,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rebaseline {
  Required,
  Unneeded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentBuild {
  Complete,
  Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentLength {
  LongEnough,
  TooShort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleAssignment {
  Assigned,
  Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubTopClass {
  SubTop,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
  Enabled,
  Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolClass {
  Symbol,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synthesis {
  Synthesized,
  Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopClass {
  Top,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopLikeClass {
  TopLike,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
  Valid,
  Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
  Hidden,
  Visible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XHeightClass {
  XHeight,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alternatives {
  Any,
  None,
}

impl From<bool> for Alternatives {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Any,
      false => Self::None,
    }
  }
}

impl From<bool> for Application {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Applied,
      false => Self::Skipped,
    }
  }
}

impl From<bool> for AxisComparison {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

impl From<bool> for BottomClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Bottom,
      false => Self::Other,
    }
  }
}

impl From<bool> for Cff2Class {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Cff2,
      false => Self::Other,
    }
  }
}

impl From<bool> for CornerShape {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Flat,
      false => Self::Angled,
    }
  }
}

impl From<bool> for CurvePosition {
  fn from(value: bool) -> Self {
    match value {
      true => Self::OnCurve,
      false => Self::OffCurve,
    }
  }
}

impl From<bool> for DefaultClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Default,
      false => Self::Other,
    }
  }
}

impl From<bool> for DigitClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Digit,
      false => Self::Other,
    }
  }
}

impl From<bool> for DirectionRelation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Opposite,
      false => Self::Other,
    }
  }
}

impl From<bool> for Emptiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flag {
  Set,
  Clear,
}

impl From<bool> for Flag {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Set,
      false => Self::Clear,
    }
  }
}

impl From<bool> for GlyphAssignment {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unassigned,
      false => Self::Assigned,
    }
  }
}

impl From<bool> for GlyphRole {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Other,
      false => Self::Base,
    }
  }
}

impl From<bool> for HintBit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Set,
      false => Self::Clear,
    }
  }
}

impl From<bool> for HintCapture {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Captured,
      false => Self::Missed,
    }
  }
}

impl From<bool> for HintPreference {
  fn from(value: bool) -> Self {
    match value {
      true => Self::PreferInterpreter,
      false => Self::PreferAutoHint,
    }
  }
}

impl From<bool> for HintReliance {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Reliant,
      false => Self::Independent,
    }
  }
}

impl From<bool> for HintRequirement {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Required,
      false => Self::Optional,
    }
  }
}

impl From<bool> for Insertion {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Inserted,
      false => Self::Skipped,
    }
  }
}

impl From<bool> for LockState {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Locked,
      false => Self::Unlocked,
    }
  }
}

impl From<bool> for LongClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Long,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LowerBound {
  Below,
  NotBelow,
}

impl From<bool> for LowerBound {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Below,
      false => Self::NotBelow,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Maximum {
  Within,
  Outside,
}

impl From<bool> for Maximum {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Within,
      false => Self::Outside,
    }
  }
}

impl From<bool> for Membership {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Minimum {
  Reached,
  NotReached,
}

impl From<bool> for Minimum {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Reached,
      false => Self::NotReached,
    }
  }
}

impl From<bool> for NeutralClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Neutral,
      false => Self::Other,
    }
  }
}

impl From<bool> for Orientation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Horizontal,
      false => Self::Vertical,
    }
  }
}

impl From<bool> for Overlap {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Overlapping,
      false => Self::Disjoint,
    }
  }
}

impl From<bool> for PairClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pair,
      false => Self::Other,
    }
  }
}

impl From<bool> for PairTopClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::PairTop,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternMatch {
  Matched,
  Mismatched,
}

impl From<bool> for PatternMatch {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Matched,
      false => Self::Mismatched,
    }
  }
}

impl From<bool> for Presence {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

impl From<bool> for Rebaseline {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Required,
      false => Self::Unneeded,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Requirements {
  Met,
  Unmet,
}

impl From<bool> for Requirements {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Met,
      false => Self::Unmet,
    }
  }
}

impl From<bool> for SegmentBuild {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Complete,
      false => Self::Incomplete,
    }
  }
}

impl From<bool> for SegmentLength {
  fn from(value: bool) -> Self {
    match value {
      true => Self::LongEnough,
      false => Self::TooShort,
    }
  }
}

impl From<bool> for StyleAssignment {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Assigned,
      false => Self::Unchanged,
    }
  }
}

impl From<bool> for SubTopClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::SubTop,
      false => Self::Other,
    }
  }
}

impl From<bool> for Switch {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Enabled,
      false => Self::Disabled,
    }
  }
}

impl From<bool> for SymbolClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Symbol,
      false => Self::Other,
    }
  }
}

impl From<bool> for Synthesis {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Synthesized,
      false => Self::Original,
    }
  }
}

impl From<bool> for TopClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Top,
      false => Self::Other,
    }
  }
}

impl From<bool> for TopLikeClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::TopLike,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpperBound {
  Above,
  NotAbove,
}

impl From<bool> for UpperBound {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Above,
      false => Self::NotAbove,
    }
  }
}

impl From<bool> for Validity {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

impl From<bool> for Visibility {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Hidden,
      false => Self::Visible,
    }
  }
}

impl From<bool> for XHeightClass {
  fn from(value: bool) -> Self {
    match value {
      true => Self::XHeight,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompactFontVersion {
  Second,
  First,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContourKind {
  AllOffCurve,
  Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlushReason {
  Close,
  Continue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HintDirection {
  Descending,
  Ascending,
}

impl From<bool> for HintDirection {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Descending,
      false => Self::Ascending,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HintEdge {
  Bottom,
  Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HintPass {
  Initial,
  Subsequent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintValidation {
  Pedantic,
  Lenient,
}

impl From<bool> for HintValidation {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Pedantic,
      false => Self::Lenient,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlineHinting {
  Hinted,
  Unhinted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointLocation {
  Start,
  Continuation,
}

impl From<bool> for PointLocation {
  fn from(enabled: bool) -> Self {
    match enabled {
      true => Self::Start,
      false => Self::Continuation,
    }
  }
}
