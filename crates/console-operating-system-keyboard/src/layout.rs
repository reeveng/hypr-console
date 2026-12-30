//! The native layout may be a fixed USB mapping. Hosted compositors use
//! a layout name and variant to compile their keymap.

use crate::Effect;
use console_core_never::Never;

pub trait KeyboardLayout {
  type Layout: Default;

  #[doc = "Absence selects the platform default. A selected mapping owns every key,"]
  #[doc = "including keys for which it produces no text."]
  fn selected(&mut self) -> Result<Option<Self::Layout>, Never>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn configured<Provider: KeyboardLayout>() -> impl Effect<Provider::Layout, Never, Provider> {
  |provider: &mut Provider| {
    let Ok(layout) = provider.selected();
    Ok(match layout {
      Some(selected) => selected,
      None => Provider::Layout::default(),
    })
  }
}
