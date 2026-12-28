//! Only a child parked on a key may receive input. A full pipe must be
//! drained on cancellation. Logout cancels either wait, even when the
//! terminal is hidden. Busy requests leave the saved context untouched.
use console_core_state_machine::Never;

#[derive(Clone, Copy)]
pub(crate) enum Command {
  Input,
  Stream,
  Fault,
  Logout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wait {
  Key(u64),
  Space,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Plan {
  Start(Launch),
  Resume(u64),
  Cancel,
  Busy,
  Empty,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Launch {
  Input,
  Stream,
  Fault,
}

impl Command {
  pub(super) fn plan(self, active: Option<Wait>) -> Result<Plan, Never> {
    match active {
      None => self.idle(),
      Some(wait) => self.running(wait),
    }
  }

  fn idle(self) -> Result<Plan, Never> {
    Ok(match self {
      Self::Input => Plan::Start(Launch::Input),
      Self::Stream => Plan::Start(Launch::Stream),
      Self::Fault => Plan::Start(Launch::Fault),
      Self::Logout => Plan::Empty,
    })
  }

  fn running(self, wait: Wait) -> Result<Plan, Never> {
    Ok(match (self, wait) {
      (Self::Stream | Self::Logout, _) => Plan::Cancel,
      (Self::Input, Wait::Key(token)) => Plan::Resume(token),
      (Self::Input, Wait::Space) | (Self::Fault, _) => Plan::Busy,
    })
  }
}
