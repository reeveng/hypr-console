//! Classification at the boundaries of geometric tests.
pub(crate) enum Occupancy {
  Empty,
  Occupied,
}

impl From<bool> for Occupancy {
  fn from(empty: bool) -> Self {
    match empty {
      true => Self::Empty,
      false => Self::Occupied,
    }
  }
}

pub(crate) enum Precision {
  Finite,
  NonFinite,
}

impl From<bool> for Precision {
  fn from(finite: bool) -> Self {
    match finite {
      true => Self::Finite,
      false => Self::NonFinite,
    }
  }
}

pub(crate) enum Location {
  Inside,
  Outside,
}

impl From<bool> for Location {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

pub(crate) use console_core_computer_concepts::Equality;

pub(crate) enum CriterionMet {
  Satisfied,
  Unsatisfied,
}

impl From<bool> for CriterionMet {
  fn from(satisfied: bool) -> Self {
    match satisfied {
      true => Self::Satisfied,
      false => Self::Unsatisfied,
    }
  }
}
