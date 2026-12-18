//! A managed window's identity and desired placement. Adapters keep their
//! own surface objects, configuration acknowledgements and pixel buffers.

use crate::{Activation, WindowMode, WindowState};
use alloc::string::String;
use console_core_geometry::Rectangle;
use console_core_state_machine::Never;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
  pub app_id: String,
  pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedWindow {
  pub id: u64,
  pub identity: Identity,
  pub initial: Identity,
  pub tag: Option<String>,
  pub desired: WindowState,
}

impl ManagedWindow {
  pub fn new(id: u64) -> Result<Self, Never> {
    Ok(Self {
      id,
      identity: Identity::default(),
      initial: Identity::default(),
      tag: None,
      desired: WindowState {
        area: Rectangle::default(),
        mode: WindowMode::Tiled,
        activation: Activation::Inactive,
      },
    })
  }

  pub fn mapped(&mut self) -> Result<(), Never> {
    self.initial.clone_from(&self.identity);
    self.tag = None;
    Ok(())
  }

  pub fn place(&mut self, state: WindowState) -> Result<(), Never> {
    self.desired = state;
    Ok(())
  }

  pub fn remember_mode(&mut self, mode: WindowMode) -> Result<(), Never> {
    self.place(WindowState {
      mode,
      ..self.desired
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn mapping_freezes_the_launch_identity_until_remap() {
    let Ok(mut window) = ManagedWindow::new(1);
    window.identity.title = String::from("first");
    let Ok(()) = window.mapped();
    window.tag = Some(String::from("launch-1"));
    window.identity.title = String::from("second");
    assert_eq!(window.initial.title, "first");
    let Ok(()) = window.mapped();
    assert_eq!(window.initial.title, "second");
    assert!(window.tag.is_none());
  }
}
