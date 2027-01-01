//! Font model interop for Skrifa and HarfRust.
//!
//! This should not be used directly.

use crate::model::font::Font;
use alloc::boxed::Box;
use core::any::Any;

pub fn _get_or_init_shaping_data(
  font: &Font,
  f: impl FnOnce() -> Box<dyn Any + Send + Sync>,
) -> Result<&dyn Any, console_core_never::Never> {
  Ok(&**font.0.shaping_data.get_or_init(|| f()))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn recover_shaping_data() -> ::core::result::Result<(), crate::test_support::Failure> {
    struct ShapingData {
      arg: i32,
    }

    let font = Font::new(console_core_font_fixtures::AHEM, 0)?;
    let Ok(data) = _get_or_init_shaping_data(&font, || Box::new(ShapingData { arg: -42 }));
    let actual =
      crate::test_support::fixture_value(data.downcast_ref::<ShapingData>(), "fixture value")?;
    assert_eq!(actual.arg, -42);
    ::core::result::Result::Ok(())
  }
}
