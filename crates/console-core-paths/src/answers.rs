//! The categories returned by this crate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsEvenAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadTooCurvyAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubicTooCurvyAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheapDistExceedsLimitAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

impl From<bool> for Emptiness {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasValidTangentAnswer {
  Yes,
  No,
}

impl From<bool> for HasValidTangentAnswer {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsZeroLengthSincePointAnswer {
  Yes,
  No,
}

impl From<bool> for IsZeroLengthSincePointAnswer {
  fn from(zero_length: bool) -> Self {
    match zero_length {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnSameSideAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BetweenAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainsAnswer {
  Yes,
  No,
}

impl From<bool> for ContainsAnswer {
  fn from(contains: bool) -> Self {
    match contains {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubicStrokeAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubicMidOnLineAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreJoinToAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadStrokeAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasOnlyMoveToAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsCurrentContourEmptyAnswer {
  Yes,
  No,
}

impl From<bool> for IsCurrentContourEmptyAnswer {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsClockwiseAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetNormalUnitNormalAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetNormalUnitNormal2Answer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnPtrEqAnswer {
  Yes,
  No,
}

impl From<bool> for FnPtrEqAnswer {
  fn from(same_address: bool) -> Self {
    match same_address {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitAnswer {
  Yes,
  No,
}

impl From<bool> for InitAnswer {
  fn from(initialized: bool) -> Self {
    match initialized {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitWithStartAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitWithEndAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DegenerateVectorAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadInLineAnswer {
  Yes,
  No,
}

impl From<bool> for QuadInLineAnswer {
  fn from(on_line: bool) -> Self {
    match on_line {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointsWithinDistAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharpAngleAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtInQuadBoundsAnswer {
  Yes,
  No,
}

impl From<bool> for PtInQuadBoundsAnswer {
  fn from(within_bounds: bool) -> Self {
    match within_bounds {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubicInLineAnswer {
  Yes,
  No,
}

impl From<bool> for CubicInLineAnswer {
  fn from(on_line: bool) -> Self {
    match on_line {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsFiniteAnswer {
  Yes,
  No,
}

impl From<bool> for IsFiniteAnswer {
  fn from(finite: bool) -> Self {
    match finite {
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
pub enum IsIdentityAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsScaleAnswer {
  Yes,
  No,
}

impl From<bool> for IsScaleAnswer {
  fn from(only_scale: bool) -> Self {
    match only_scale {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsSkewAnswer {
  Yes,
  No,
}

impl From<bool> for IsSkewAnswer {
  fn from(only_skew: bool) -> Self {
    match only_skew {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsTranslateAnswer {
  Yes,
  No,
}

impl From<bool> for IsTranslateAnswer {
  fn from(only_translation: bool) -> Self {
    match only_translation {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsScaleTranslateAnswer {
  Yes,
  No,
}

impl From<bool> for IsScaleTranslateAnswer {
  fn from(only_scale_and_translation: bool) -> Self {
    match only_scale_and_translation {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasScaleAnswer {
  Yes,
  No,
}

impl From<bool> for HasScaleAnswer {
  fn from(has_scale: bool) -> Self {
    match has_scale {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasSkewAnswer {
  Yes,
  No,
}

impl From<bool> for HasSkewAnswer {
  fn from(has_skew: bool) -> Self {
    match has_skew {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasTranslateAnswer {
  Yes,
  No,
}

impl From<bool> for HasTranslateAnswer {
  fn from(has_translation: bool) -> Self {
    match has_translation {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsZeroAnswer {
  Yes,
  No,
}

impl From<bool> for IsZeroAnswer {
  fn from(zero: bool) -> Self {
    match zero {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlmostEqualAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqualsWithinToleranceAnswer {
  Yes,
  No,
}

impl From<bool> for EqualsWithinToleranceAnswer {
  fn from(equal: bool) -> Self {
    match equal {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizeAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetNormalizeAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanNormalizeAnswer {
  Yes,
  No,
}

impl From<bool> for CanNormalizeAnswer {
  fn from(normalizable: bool) -> Self {
    match normalizable {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetLengthAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetLengthFromAnswer {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetPointLengthAnswer {
  Yes,
  No,
}
