//! ConsoleOS uses a USB character map without a filesystem or environment.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;
pub use console_kernel::usb_keyboard::Shift;
use console_operating_system_keyboard::Effect;
pub use console_operating_system_keyboard::{layout, lookup};
use layout::KeyboardLayout;

#[derive(Clone, Copy)]
pub struct Mapping(pub fn(u16, Shift) -> Result<Option<char>, Never>);

impl Default for Mapping {
  fn default() -> Self {
    Self(console_kernel::usb_keyboard::character)
  }
}

#[derive(Default)]
pub struct Keyboard {
  pub mapping: Option<Mapping>,
}

impl KeyboardLayout for Keyboard {
  type Layout = Mapping;

  fn selected(&mut self) -> Result<Option<Mapping>, Never> {
    Ok(self.mapping)
  }
}

impl Keyboard {
  pub fn character(&mut self, usage: u16, shift: Shift) -> Result<Option<char>, Never> {
    let Ok(Mapping(translate)) = layout::configured().run(self);
    translate(usage, shift)
  }
}

pub fn character(usage: u16, shift: Shift) -> Result<Option<char>, Never> {
  Keyboard::default().character(usage, shift)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_supplied_mapping_owns_text_and_the_default_preserves_usb_letters() {
    let mut keyboard = Keyboard::default();
    assert_eq!(keyboard.character(0x0b, Shift::Pressed), Ok(Some('H')));
    assert_eq!(keyboard.character(0x0f, Shift::Clear), Ok(Some('l')));
    keyboard.mapping = Some(Mapping(|code, _| Ok((code == 0x0b).then_some('λ'))));
    assert_eq!(keyboard.character(0x0b, Shift::Pressed), Ok(Some('λ')));
    assert_eq!(keyboard.character(0x0f, Shift::Clear), Ok(None));
    let bindings: &[(u16, char)] = &[(0x0b, 'h'), (0x0f, 'l')];

    for (usage, action) in bindings {
      assert_eq!(
        console_operating_system_keyboard::run_shared(lookup(*usage), bindings),
        Ok(Some(*action))
      );
    }
  }
}
