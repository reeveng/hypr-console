//! Data structures useful for font work.

pub mod int_set {
  pub use console_core_integer_sets::*;
}

pub use int_set::IntSet;
pub use int_set::U32Set;

mod range_set;
pub use range_set::RangeSet;
