//! The categories returned by this crate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasValidTransformAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsVisibleElementAnswer {
  Yes,
  No,
}

impl From<bool> for IsVisibleElementAnswer {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsValidAnswer {
  Yes,
  No,
}

impl From<bool> for IsValidAnswer {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessPaintAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendAttributeAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveInheritAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeMatch {
  Matches,
  Different,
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
pub enum IsGraphicAnswer {
  Yes,
  No,
}

impl From<bool> for IsGraphicAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsGradientAnswer {
  Yes,
  No,
}

impl From<bool> for IsGradientAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsPaintServerAnswer {
  Yes,
  No,
}

impl From<bool> for IsPaintServerAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsPresentationAnswer {
  Yes,
  No,
}

impl From<bool> for IsPresentationAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsInheritableAnswer {
  Yes,
  No,
}

impl From<bool> for IsInheritableAnswer {
  fn from(inheritable: bool) -> Self {
    match inheritable {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowsInheritValueAnswer {
  Yes,
  No,
}

impl From<bool> for AllowsInheritValueAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsNonInheritableAnswer {
  Yes,
  No,
}

impl From<bool> for IsNonInheritableAnswer {
  fn from(applies: bool) -> Self {
    match applies {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsConditionPassedAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsValidSysLangAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasInputAnswer {
  Yes,
  No,
}

impl From<bool> for HasInputAnswer {
  fn from(has_input: bool) -> Self {
    match has_input {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreserveAlphaAnswer {
  Yes,
  No,
}

impl From<bool> for PreserveAlphaAnswer {
  fn from(preserve: bool) -> Self {
    match preserve {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StitchTilesAnswer {
  Yes,
  No,
}

impl From<bool> for StitchTilesAnswer {
  fn from(stitch: bool) -> Self {
    match stitch {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsDefaultAnswer {
  Yes,
  No,
}

impl From<bool> for IsDefaultAnswer {
  fn from(is_default: bool) -> Self {
    match is_default {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmallCapsAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyKerningAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsVisibleAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseShapeAntialiasingAnswer {
  Yes,
  No,
}

impl From<bool> for UseShapeAntialiasingAnswer {
  fn from(antialias: bool) -> Self {
    match antialias {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolateAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShouldIsolateAnswer {
  Yes,
  No,
}

impl From<bool> for ShouldIsolateAnswer {
  fn from(isolate: bool) -> Self {
    match isolate {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasTextNodesAnswer {
  Yes,
  No,
}

impl From<bool> for HasTextNodesAnswer {
  fn from(has_text: bool) -> Self {
    match has_text {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasDefsNodesAnswer {
  Yes,
  No,
}

impl From<bool> for HasDefsNodesAnswer {
  fn from(has_definitions: bool) -> Self {
    match has_definitions {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasTextPathsAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasXlinkAnswer {
  Yes,
  No,
}

impl From<bool> for HasXlinkAnswer {
  fn from(linked: bool) -> Self {
    match linked {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub(crate) enum SetInsertion {
  Inserted,
  AlreadyPresent,
}

impl From<bool> for SetInsertion {
  fn from(inserted: bool) -> Self {
    match inserted {
      true => Self::Inserted,
      false => Self::AlreadyPresent,
    }
  }
}
