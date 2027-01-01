//! Font data sources.

use super::{FontBlob, FontTableFunction};
use alloc::sync::Arc;
use console_core_font_types::Tag;

#[derive(Clone)]
pub enum FontSource {
  Blob(FontBlob),
  TableFunction(FontTableFunction),
}

impl<T: Into<FontBlob>> From<T> for FontSource {
  fn from(value: T) -> Self {
    Self::Blob(<_ as ::core::convert::Into<
      crate::model::font::blob::FontBlob,
    >>::into(value))
  }
}

impl From<Arc<dyn Fn(Tag) -> Option<FontBlob> + Send + Sync>> for FontSource {
  fn from(value: Arc<dyn Fn(Tag) -> Option<FontBlob> + Send + Sync>) -> Self {
    let Ok(parsed_new) = FontTableFunction::new(value);
    Self::TableFunction(parsed_new)
  }
}

impl From<FontTableFunction> for FontSource {
  fn from(value: FontTableFunction) -> Self {
    Self::TableFunction(value)
  }
}
