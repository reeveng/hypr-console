//! The Q35 harness gives each controller a single owner. Probing a sibling
//! controller as a keyboard could reset a mounted disk or an active tablet.
use console_core_never::Never;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
  Keyboard,
  Tablet,
  Volume,
}

impl Owner {
  pub(super) fn emulated(requester: u16) -> Result<Self, Never> {
    Ok(match requester {
      0x48 => Self::Tablet,
      0x50 => Self::Volume,
      _ => Self::Keyboard,
    })
  }
}
