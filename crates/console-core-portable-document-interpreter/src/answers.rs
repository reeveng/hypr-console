//! The words this crate says where a `bool` used to stand, for an answer it gives and for a choice
//! a caller makes. Each is two named outcomes, so a reader of a call site sees which one it is.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CffProgram {
  Cff,
  NotCff,
}

impl From<bool> for CffProgram {
  fn from(is_cff: bool) -> Self {
    match is_cff {
      true => Self::Cff,
      false => Self::NotCff,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CidKeying {
  CidKeyed,
  NameKeyed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Containment {
  Inside,
  Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraySpace {
  DeviceGray,
  NotDeviceGray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSize {
  Decodable,
  TooLarge,
}

impl From<bool> for ImageSize {
  fn from(fits: bool) -> Self {
    match fits {
      true => Self::Decodable,
      false => Self::TooLarge,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexedSpace {
  Indexed,
  NotIndexed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
  Smooth,
  Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabProfile {
  Lab,
  NotLab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Masking {
  Masked,
  Unmasked,
}

impl From<bool> for Masking {
  fn from(masked: bool) -> Self {
    match masked {
      true => Self::Masked,
      false => Self::Unmasked,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nesting {
  Entered,
  TooDeep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionalContent {
  Begun,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintOperation {
  Stroke,
  Fill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintBudget {
  Granted,
  Spent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternSpace {
  Pattern,
  NotPattern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serifs {
  Serif,
  SansSerif,
}

impl From<bool> for Serifs {
  fn from(serif: bool) -> Self {
    match serif {
      true => Self::Serif,
      false => Self::SansSerif,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slant {
  Italic,
  Upright,
}

impl From<bool> for Slant {
  fn from(italic: bool) -> Self {
    match italic {
      true => Self::Italic,
      false => Self::Upright,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spacing {
  Monospace,
  Proportional,
}

impl From<bool> for Spacing {
  fn from(monospace: bool) -> Self {
    match monospace {
      true => Self::Monospace,
      false => Self::Proportional,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrgbProfile {
  Srgb,
  NotSrgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbolism {
  NonSymbolic,
  Symbolic,
}

impl From<bool> for Symbolism {
  fn from(symbolic: bool) -> Self {
    match symbolic {
      true => Self::Symbolic,
      false => Self::NonSymbolic,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type1Program {
  Type1,
  NotType1,
}

impl From<bool> for Type1Program {
  fn from(is_type1: bool) -> Self {
    match is_type1 {
      true => Self::Type1,
      false => Self::NotType1,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
  Visible,
  Hidden,
}

impl From<bool> for Visibility {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Visible,
      false => Self::Hidden,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
  Bold,
  Regular,
}

impl From<bool> for Weight {
  fn from(bold: bool) -> Self {
    match bold {
      true => Self::Bold,
      false => Self::Regular,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritingMode {
  Horizontal,
  Vertical,
}
