//! Civil reminders use the displayed date. A six-second timer uses elapsed
//! time, even when the user advances the date. Claim both before rearming.

use console_core_time::Duration;
use console_operating_system_consoleos::timers::Timer;
use console_program_contract::services::{Clock, kernel::Fault};

pub(super) const DAY: Duration = Duration::from_secs(86_400);
const DELAY: Duration = Duration::from_secs(6);

#[derive(Default)]
pub(super) struct Reminders {
  timer: Timer,
  alarm: Option<Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Due {
  Neither,
  Timer,
  Alarm,
  Both,
}

impl Reminders {
  pub(super) fn claim(&mut self, elapsed: Duration, civil: Duration) -> Result<Due, Fault> {
    let relative = self.timer.advance(elapsed)?;
    let absolute = self.alarm.take_if(|due| *due <= civil);
    Ok(match (relative, absolute) {
      (None, None) => Due::Neither,
      (Some(_), None) => Due::Timer,
      (None, Some(_)) => Due::Alarm,
      (Some(_), Some(_)) => Due::Both,
    })
  }

  pub(super) fn arm(&mut self, civil: Duration) -> Result<(), Fault> {
    let due = civil
      .checked_add(DAY)
      .and_then(|tomorrow| tomorrow.checked_add(DELAY))
      .ok_or(Fault::OutOfRange)?;
    let _scheduled = self.timer.schedule(DELAY)?;
    self.alarm = Some(due);
    Ok(())
  }
}
