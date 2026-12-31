//! Order ready outputs by time remaining until the next expected retrace.
//! Completion receipt and dispatch use the same local clock. Never delay
//! a submit to wait for the estimate, or infer a period for adaptive sync.

use super::{AdaptiveSync, Duration, DurationArithmetic, Never, NonZeroU32, OutputId};
use console_core_arithmetic::WithinLimitsSubtract;
use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Deadlines {
  fixed: BTreeMap<OutputId, Fixed>,
  pub(super) ready: Vec<OutputId>,
}

struct Fixed {
  observed: Duration,
  period_ns: u128,
}

impl Deadlines {
  pub(super) fn observe(
    &mut self,
    output: OutputId,
    now: Duration,
    sync: AdaptiveSync,
    rate: Option<NonZeroU32>,
  ) -> Result<(), Never> {
    match (sync, rate) {
      (AdaptiveSync::On, Some(_) | None) | (AdaptiveSync::Off | AdaptiveSync::Default, None) => {
        let _previous = self.fixed.remove(&output);
      }
      (AdaptiveSync::Off | AdaptiveSync::Default, Some(millihertz)) => {
        let period_ns = 1_000_000_000_000_u128.div_ceil(u128::from(millihertz.get()));
        let _previous = self.fixed.insert(
          output,
          Fixed {
            observed: now,
            period_ns,
          },
        );
      }
    }

    Ok(())
  }

  pub(super) fn order(&mut self, now: Duration) -> Result<(), Never> {
    self.ready.sort_unstable_by_key(|id| {
      let remaining = match self.fixed.get(id) {
        Some(fixed) => {
          let elapsed = now.within_limits_subtract(fixed.observed).as_nanos();
          let phase = elapsed.rem_euclid(fixed.period_ns);
          fixed.period_ns.within_limits_subtract(phase)
        }
        None => 0,
      };
      Reverse((remaining, *id))
    });
    Ok(())
  }

  pub(super) fn reset(&mut self) -> Result<(), Never> {
    self.fixed.clear();
    self.ready.clear();
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn closest_retrace_wins_and_variable_refresh_does_not_wait() {
    let slow = OutputId(1);
    let fast = OutputId(2);
    let mut deadlines = Deadlines::default();
    let Ok(()) = deadlines.observe(
      slow,
      Duration::ZERO,
      AdaptiveSync::Off,
      NonZeroU32::new(60_000),
    );
    let Ok(()) = deadlines.observe(
      fast,
      Duration::ZERO,
      AdaptiveSync::Off,
      NonZeroU32::new(144_000),
    );
    deadlines.ready.extend([slow, fast]);
    let Ok(()) = deadlines.order(Duration::from_millis(6));
    assert_eq!(deadlines.ready.last(), Some(&fast));
    let Ok(()) = deadlines.order(Duration::from_millis(15));
    assert_eq!(deadlines.ready.last(), Some(&slow));
    let Ok(()) = deadlines.observe(
      fast,
      Duration::from_millis(15),
      AdaptiveSync::On,
      NonZeroU32::new(144_000),
    );
    let Ok(()) = deadlines.order(Duration::from_millis(15));
    assert_eq!(deadlines.ready.last(), Some(&fast));
    let Ok(()) = deadlines.reset();
    assert_eq!(deadlines.fixed.len(), 0);
    assert_eq!(deadlines.ready.len(), 0);
  }
}
