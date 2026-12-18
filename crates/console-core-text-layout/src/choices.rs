//! Choices at the boundaries of shaping and editing.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pruning {
  Discard,
  Preserve,
}

impl From<bool> for Pruning {
  fn from(discard: bool) -> Self {
    match discard {
      true => Self::Discard,
      false => Self::Preserve,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redraw {
  Needed,
  Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundarySide {
  Before,
  After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDirection {
  Forward,
  Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delimiters {
  Included,
  Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modification {
  Different,
  Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyHandling {
  PassThrough,
  Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDirection {
  RightToLeft,
  LeftToRight,
}

impl From<bool> for TextDirection {
  fn from(right_to_left: bool) -> Self {
    match right_to_left {
      true => Self::RightToLeft,
      false => Self::LeftToRight,
    }
  }
}

impl From<console_core_text_direction::Direction> for TextDirection {
  fn from(direction: console_core_text_direction::Direction) -> Self {
    match direction {
      console_core_text_direction::Direction::RightToLeft => Self::RightToLeft,
      console_core_text_direction::Direction::LeftToRight => Self::LeftToRight,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whitespace {
  Blank,
  Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAlignment {
  Congruent,
  Incongruent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
  Present,
  Absent,
}

impl From<bool> for Presence {
  fn from(present: bool) -> Self {
    match present {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoration {
  Decorated,
  Plain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DecorationLine {
  #[default]
  Hidden,
  Visible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
  Compatible,
  Incompatible,
}

impl From<bool> for Compatibility {
  fn from(compatible: bool) -> Self {
    match compatible {
      true => Self::Compatible,
      false => Self::Incompatible,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spacing {
  Monospaced,
  Proportional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reshaping {
  Needed,
  Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
  Exceeds,
  Within,
}
