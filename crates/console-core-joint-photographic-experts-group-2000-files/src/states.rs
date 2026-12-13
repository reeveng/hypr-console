//! The named states a decoder or container reports.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Significance {
  Insignificant,
  Significant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZeroCoding {
  NotCoded,
  Coded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStripeNeighbor {
  Absent,
  Present,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precincts {
  Default,
  Explicit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SopMarkers {
  Excluded,
  Permitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EphMarkers {
  Absent,
  Required,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderEnd {
  Pending,
  Reached,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StuffBit {
  Absent,
  Required,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaChannel {
  Absent,
  Present,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationMode {
  Lenient,
  Strict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
  ResolveColors,
  KeepIndices,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum ContextReset {
  #[default]
  Retain,
  Reset,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum SegmentationSymbols {
  #[default]
  Omitted,
  Included,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ComponentTransform {
  Disabled,
  Enabled,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum SelectiveBypass {
  #[default]
  Disabled,
  Enabled,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum PassTermination {
  #[default]
  AtSegmentEnd,
  AfterEachPass,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum VerticalContext {
  #[default]
  Full,
  Causal,
}
