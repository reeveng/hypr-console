//! The polling driver receives time and pauses from a clock. Tests can
//! advance the clock during a probe or inspect each requested pause.

use alloc::vec::Vec;
use console_core_never::Never;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
pub trait Clock {
  fn elapsed(&self) -> Result<Duration, Never>;

  fn pause(&mut self, gap: Duration) -> Result<(), Never>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestClock {
  pub elapsed: Duration,
  pub paused: Vec<Duration>,
}

impl TestClock {
  pub fn adjust(&mut self, by: Duration) -> Result<(), Never> {
    self.elapsed = self.elapsed.within_limits_add(by);

    Ok(())
  }
}

impl Clock for TestClock {
  fn elapsed(&self) -> Result<Duration, Never> {
    Ok(self.elapsed)
  }

  fn pause(&mut self, gap: Duration) -> Result<(), Never> {
    self.paused.push(gap);

    self.adjust(gap)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::vec;

  #[test]
  fn a_test_clock_moves_only_when_it_is_paused_or_adjusted() {
    let mut clock = TestClock::default();
    let Ok(before) = clock.elapsed();
    let Ok(()) = clock.pause(Duration::from_secs(20));
    let Ok(()) = clock.adjust(Duration::from_millis(5));
    let Ok(after) = clock.elapsed();

    assert_eq!(before, Duration::ZERO);
    assert_eq!(after, Duration::from_millis(20_005));
    assert_eq!(
      clock.paused,
      vec![Duration::from_secs(20)],
      "an adjustment is time passing, not a pause"
    );
  }
}
