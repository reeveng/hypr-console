//! One observation preserves the maximum across arbitrary sensor limits.
//! Each error counter advances independently, including across resets.

use super::{Component, Counters, Hardware, Level, Millidegrees, Thermal};

fn sensor() -> Thermal {
  Thermal {
    current: Millidegrees(kani::any()),
    high: kani::any::<Option<i32>>().map(Millidegrees),
    critical: kani::any::<Option<i32>>().map(Millidegrees),
  }
}

#[kani::proof]
fn no_known_warning_or_critical_limit_is_missed() {
  let reading = sensor();
  let Ok(level) = reading.level();

  if let Some(critical) = reading.critical {
    if reading.current >= critical {
      assert_eq!(level, Level::Critical);
      return;
    }
  }

  if let Some(high) = reading.high {
    if reading.current >= high {
      assert_eq!(level, Level::High);
      return;
    }
  }

  match (reading.high, reading.critical) {
    (None, None) => assert_eq!(level, Level::Unknown),
    (Some(_), _) | (_, Some(_)) => assert_eq!(level, Level::Below),
  }
}

#[kani::proof]
fn observing_another_sensor_never_hides_the_more_severe_reading() {
  let first = sensor();
  let second = sensor();
  let Ok(a) = first.level();
  let Ok(b) = second.level();
  let mut readings = Hardware::default();
  let Ok(()) = readings.observe(Component::Memory, first);
  assert_eq!(readings.memory, Some(first));
  let Ok(()) = readings.observe(Component::Memory, second);
  let expected = match a.cmp(&b) {
    core::cmp::Ordering::Less => second,
    core::cmp::Ordering::Greater => first,
    core::cmp::Ordering::Equal if first.current < second.current => second,
    core::cmp::Ordering::Equal => first,
  };
  assert_eq!(readings.memory, Some(expected));
  kani::cover!(a == Level::Critical && b == Level::High && first.current < second.current);
  kani::cover!(a == Level::High && b == Level::Unknown && first.current < second.current);
}

fn counters() -> Counters {
  Counters {
    corrected: kani::any(),
    uncorrected: kani::any(),
    fatal: kani::any(),
  }
}

fn check_delta(previous: Option<u64>, current: Option<u64>, delta: Option<u64>) {
  match (previous, current) {
    (Some(before), Some(after)) if before <= after => {
      assert_eq!(
        delta.and_then(|increase| before.checked_add(increase)),
        Some(after)
      );
    }
    (Some(_), Some(_)) | (None, _) | (_, None) => assert_eq!(delta, None),
  }
}

#[kani::proof]
fn missing_and_reset_counters_cannot_produce_a_delta() {
  let previous = counters();
  let current = counters();
  let Ok(change) = current.increase(previous);
  check_delta(previous.corrected, current.corrected, change.corrected);
  check_delta(
    previous.uncorrected,
    current.uncorrected,
    change.uncorrected,
  );
  check_delta(previous.fatal, current.fatal, change.fatal);
  kani::cover!(previous.corrected == Some(u64::MAX) && current.corrected == Some(0));
}
