//! Protection observed by a session supervisor.

use console_core_state_machine::Never;

pub mod switching;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protection {
  Unlocked,
  Securing,
  Locked,
}

#[doc = "A guarded stop is decided on the compositor turn that consumes the command."]
#[doc = "Securing already excludes a switch, even before the lock surface is visible."]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardedStop {
  Accepted,
  RefusedWhileSecuring,
  RefusedWhileLocked,
}

impl Protection {
  pub fn guarded_stop(self) -> Result<GuardedStop, Never> {
    Ok(match self {
      Self::Unlocked => GuardedStop::Accepted,
      Self::Securing => GuardedStop::RefusedWhileSecuring,
      Self::Locked => GuardedStop::RefusedWhileLocked,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_stop_requires_the_session_to_be_fully_unlocked() {
    for (protection, expected) in [
      (Protection::Unlocked, GuardedStop::Accepted),
      (Protection::Securing, GuardedStop::RefusedWhileSecuring),
      (Protection::Locked, GuardedStop::RefusedWhileLocked),
    ] {
      let Ok(decision) = protection.guarded_stop();
      assert_eq!(decision, expected);
    }
  }
}
