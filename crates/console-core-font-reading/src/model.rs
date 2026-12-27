//! Higher level interface for accessing font data.

pub mod pen;

#[cfg(any(test, feature = "experimental_font_api"))]
mod once;

#[cfg(any(test, feature = "experimental_font_api"))]
mod font;

#[cfg(any(test, feature = "experimental_font_api"))]
pub use font::{
  Font, FontBlob, FontContainer, FontFeatureVariations, FontFormat, FontInstance,
  FontInstanceBuilder, FontKind, FontSource, FontTableFunction, FontTables, FontVariation,
  NormalizedCoord, interop,
};

#[cfg(any(test, feature = "experimental_font_api"))]
#[doc(hidden)]
pub mod _font_interop {
  pub use super::interop::*;
}
