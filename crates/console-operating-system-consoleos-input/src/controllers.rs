//! A keyboard probe must not reset a mounted disk or an active tablet.
//! The emulator can assign a separate controller to each device.
use console_core_never::Never;

pub enum Controllers {
  Keyboard,
  Dedicated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
  Keyboard,
  Tablet,
  Volume,
}

impl Controllers {
  pub fn owner(&self, requester: u16) -> Result<Owner, Never> {
    Ok(match (self, requester) {
      (Self::Dedicated, 0x48) => Owner::Tablet,
      (Self::Dedicated, 0x50) => Owner::Volume,
      (Self::Keyboard, _) | (Self::Dedicated, _) => Owner::Keyboard,
    })
  }
}
