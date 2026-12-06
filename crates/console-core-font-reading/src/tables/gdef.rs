//! the [GDEF] table
//!
//! [GDEF]: https://docs.microsoft.com/en-us/typography/opentype/spec/gdef

pub use super::layout::{ClassDef, CoverageTable, DeviceOrVariationIndex};

use super::variations::ItemVariationStore;

include!("../../../../generated/console-core-font-reading/generated_gdef.rs");
