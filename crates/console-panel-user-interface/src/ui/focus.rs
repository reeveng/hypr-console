//! Keyboard navigation shared by focusable controls and directional grids.

pub use crate::canvas::FocusDirection;
use crate::keys::panel;
use console_core_highlight::Heading;
use console_core_never::Never;
use console_draw_surface::{KeyPress, Keysym};

#[derive(Clone, Copy)]
pub enum Modifiers {
  Plain,
  Shift,
  Shortcut,
}

impl Modifiers {
  pub fn tab(self, key: Keysym) -> Result<Option<FocusDirection>, Never> {
    Ok(match (self, key) {
      (Self::Plain, Keysym::Tab) => Some(FocusDirection::Next),
      (Self::Shift, Keysym::Tab | Keysym::ISO_Left_Tab) => Some(FocusDirection::Previous),
      _ => None,
    })
  }

  pub fn heading(self, key: Keysym) -> Result<Option<Heading>, Never> {
    let Ok(direction) = self.tab(key);

    match (direction, self) {
      (Some(FocusDirection::Next), _) => Ok(Some(Heading::Next)),
      (Some(FocusDirection::Previous), _) => Ok(Some(Heading::Previous)),
      (None, Self::Plain) => arrow(key),
      (None, Self::Shift | Self::Shortcut) => Ok(None),
    }
  }
}

pub fn tab(press: KeyPress) -> Result<Option<FocusDirection>, Never> {
  const SHIFT: u32 = 1;
  let modifiers = match press.modifiers & SHIFT {
    0 => Modifiers::Plain,
    _ => Modifiers::Shift,
  };
  traversal(press.key, modifiers)
}

pub fn traversal(key: Keysym, modifiers: Modifiers) -> Result<Option<FocusDirection>, Never> {
  match key {
    Keysym::ISO_Left_Tab => Ok(Some(FocusDirection::Previous)),
    _ => modifiers.tab(key),
  }
}

pub fn arrow(key: Keysym) -> Result<Option<Heading>, Never> {
  use panel::Command::*;
  let Ok(command) = panel::symbol(key);
  Ok(match command {
    Up => Some(Heading::Up),
    Down => Some(Heading::Down),
    Left => Some(Heading::Left),
    Right => Some(Heading::Right),
    Cancel | Back | Activate | More | PageUp | PageDown | PreviousTab | NextTab | Prefix
    | Forward | Backward | Shift | Count(_) | Other => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn shortcuts_do_not_navigate_controls() {
    assert_eq!(
      Modifiers::Plain.heading(Keysym::Tab),
      Ok(Some(Heading::Next))
    );
    assert_eq!(
      Modifiers::Shift.heading(Keysym::Tab),
      Ok(Some(Heading::Previous))
    );
    assert_eq!(
      Modifiers::Shift.heading(Keysym::ISO_Left_Tab),
      Ok(Some(Heading::Previous))
    );
    assert_eq!(
      Modifiers::Plain.heading(Keysym::Left),
      Ok(Some(Heading::Left))
    );
    assert_eq!(Modifiers::Shift.heading(Keysym::Left), Ok(None));
    assert_eq!(Modifiers::Shortcut.heading(Keysym::Tab), Ok(None));
    assert_eq!(Modifiers::Plain.heading(Keysym::ISO_Left_Tab), Ok(None));
    assert!(matches!(
      traversal(Keysym::ISO_Left_Tab, Modifiers::Plain),
      Ok(Some(FocusDirection::Previous))
    ));
  }
}
