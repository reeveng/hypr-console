#[path = "../src/generation/calendar/reminders.rs"]
mod reminders;

use console_core_time::Duration;
use console_program_contract::services::kernel::Fault;
use reminders::{Due, Reminders};

#[test]
fn advancing_the_date_can_fire_only_the_calendar_alarm() -> Result<(), Fault> {
  let mut reminders = Reminders::default();
  reminders.arm(Duration::ZERO)?;
  assert_eq!(
    reminders.claim(Duration::from_secs(5), Duration::from_secs(86_405)),
    Ok(Due::Neither)
  );
  assert_eq!(
    reminders.claim(Duration::from_secs(5), Duration::from_secs(86_406)),
    Ok(Due::Alarm)
  );
  assert_eq!(
    reminders.claim(Duration::from_secs(6), Duration::from_secs(86_407)),
    Ok(Due::Timer)
  );
  assert_eq!(
    reminders.claim(Duration::from_secs(6), Duration::from_secs(86_407)),
    Ok(Due::Neither)
  );
  Ok(())
}

#[test]
fn stale_samples_cannot_claim_either_reminder() -> Result<(), Fault> {
  let mut reminders = Reminders::default();
  let start = Duration::from_secs(10);
  let tomorrow = Duration::from_secs(86_416);
  assert_eq!(reminders.claim(start, start), Ok(Due::Neither));
  reminders.arm(start)?;
  assert_eq!(reminders.claim(Duration::ZERO, tomorrow), Err(Fault::Stale));
  assert_eq!(
    reminders.claim(Duration::from_secs(16), tomorrow),
    Ok(Due::Both)
  );
  assert_eq!(
    reminders.claim(Duration::from_secs(16), tomorrow),
    Ok(Due::Neither)
  );
  Ok(())
}

#[test]
fn rearming_replaces_both_deadlines() -> Result<(), Fault> {
  let mut reminders = Reminders::default();
  reminders.arm(Duration::ZERO)?;
  let second = Duration::from_secs(2);
  assert_eq!(reminders.claim(second, second), Ok(Due::Neither));
  reminders.arm(second)?;
  assert_eq!(
    reminders.claim(Duration::from_secs(6), Duration::from_secs(86_406)),
    Ok(Due::Neither)
  );
  assert_eq!(
    reminders.claim(Duration::from_secs(8), Duration::from_secs(86_408)),
    Ok(Due::Both)
  );
  Ok(())
}
