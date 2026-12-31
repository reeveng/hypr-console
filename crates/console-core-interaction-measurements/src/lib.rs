//! Exact latency samples for a bounded experiment. Supply timestamps from one
//! clock. Recording uses reserved space only. Sort after the measured work.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod list;
mod stages;
pub use stages::{FeedbackBudget, StageSnapshot};

use alloc::vec::Vec;
use console_core_arithmetic::{OutsideRange, checked_in};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};
use console_core_time::{Duration, DurationArithmetic};

pub const INPUT_FEEDBACK_BUDGET: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetOutcome {
  WithinBudget,
  OverBudget,
}

impl BudgetOutcome {
  pub fn input(elapsed: Duration) -> Result<Self, Never> {
    Ok(match checked_in(elapsed, ..=INPUT_FEEDBACK_BUDGET) {
      Ok(_) => Self::WithinBudget,
      Err(OutsideRange(_)) => Self::OverBudget,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedbackTimestamps {
  pub input: Duration,
  pub dispatched: Duration,
  pub committed: Duration,
  pub output: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndToEndFeedback {
  pub delivery: Duration,
  pub client: Duration,
  pub compositing: Duration,
}

impl EndToEndFeedback {
  #[must_use]
  pub fn from_timestamps(timestamps: FeedbackTimestamps) -> Result<Option<Self>, Never> {
    Ok(
      timestamps
        .dispatched
        .checked_sub(timestamps.input)
        .and_then(|delivery| {
          let client = timestamps.committed.checked_sub(timestamps.dispatched)?;
          let compositing = timestamps.output.checked_sub(timestamps.committed)?;

          Some(Self {
            delivery,
            client,
            compositing,
          })
        }),
    )
  }

  #[must_use]
  pub fn total(&self) -> Result<Duration, Never> {
    Ok(
      self
        .delivery
        .within_limits_add(self.client)
        .within_limits_add(self.compositing),
    )
  }

  #[must_use]
  pub fn outcome(&self) -> Result<BudgetOutcome, Never> {
    let Ok(total) = self.total();

    BudgetOutcome::input(total)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Distribution {
  pub p50: Duration,
  pub p95: Duration,
  pub p99: Duration,
  pub worst: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionSnapshot {
  pub deadline: Duration,
  pub measured: u64,
  pub over: u64,
  pub invalid: u64,
  pub omitted: u64,
  #[doc = "Unavailable for an empty or truncated sample."]
  pub latency: Option<Distribution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
  Missed,
  Incomplete,
  Met,
}

#[doc = "Signed change in nanoseconds. Negative values mean shorter waits."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
  pub median_ns: i128,
  pub p95_ns: i128,
  pub p99_ns: i128,
  pub worst_ns: i128,
}

impl InteractionSnapshot {
  pub fn compare(&self, before: &Self) -> Result<Option<Change>, Never> {
    let delta = |now: Duration, old: Duration| {
      let Ok(end) = console_core_number_conversion::fitted::<_, i128>(now.as_nanos());
      let Ok(start) = console_core_number_conversion::fitted::<_, i128>(old.as_nanos());
      end.within_limits_subtract(start)
    };
    Ok(self.latency.zip(before.latency).map(|(now, old)| Change {
      median_ns: delta(now.p50, old.p50),
      p95_ns: delta(now.p95, old.p95),
      p99_ns: delta(now.p99, old.p99),
      worst_ns: delta(now.worst, old.worst),
    }))
  }

  pub fn goal(&self) -> Result<Goal, Never> {
    Ok(match (self.over, self.invalid, self.latency) {
      (1.., _, _) => Goal::Missed,
      (0, 0, Some(_)) => Goal::Met,
      (0, _, _) => Goal::Incomplete,
    })
  }
}

pub struct InteractionBudget {
  samples: Vec<Duration>,
  limit: u64,
  snapshot: InteractionSnapshot,
}

impl InteractionBudget {
  pub fn new(samples: u32) -> Result<Self, Never> {
    Self::with_deadline(samples, INPUT_FEEDBACK_BUDGET)
  }

  #[doc = "Reserve at most 1,048,576 samples. Overflow still counts toward deadline misses."]
  #[doc = "If reservation fails, count all readings as omitted and withhold percentiles."]
  pub fn with_deadline(samples: u32, deadline: Duration) -> Result<Self, Never> {
    match Self::reserve(samples, deadline) {
      Ok(budget) => Ok(budget),
      Err(_allocation) => Self::empty(Vec::new(), 0, deadline),
    }
  }

  fn reserve(
    samples: u32,
    deadline: Duration,
  ) -> Result<Self, alloc::collections::TryReserveError> {
    let Ok(requested) = index(samples);
    let Ok(limit) = fixed_index(requested.min(1_048_576));
    let mut storage = Vec::new();
    storage.try_reserve_exact(requested.min(1_048_576))?;
    let Ok(budget) = Self::empty(storage, limit, deadline);
    Ok(budget)
  }

  fn empty(samples: Vec<Duration>, limit: u64, deadline: Duration) -> Result<Self, Never> {
    Ok(Self {
      samples,
      limit,
      snapshot: InteractionSnapshot {
        deadline,
        measured: 0,
        over: 0,
        invalid: 0,
        omitted: 0,
        latency: None,
      },
    })
  }

  pub fn observe(&mut self, start: Duration, end: Duration) -> Result<(), Never> {
    match end.checked_sub(start) {
      Some(elapsed) => self.record(elapsed),
      None => {
        self.snapshot.invalid = self.snapshot.invalid.within_limits_add(1);
        Ok(())
      }
    }
  }

  pub fn record(&mut self, elapsed: Duration) -> Result<(), Never> {
    let summary = &mut self.snapshot;
    summary.measured = summary.measured.within_limits_add(1);

    match checked_in(elapsed, ..=summary.deadline) {
      Err(OutsideRange(_)) => summary.over = summary.over.within_limits_add(1),
      Ok(_) => {}
    }

    match checked_in(summary.measured, ..=self.limit) {
      Ok(_) => self.samples.push(elapsed),
      Err(OutsideRange(_)) => summary.omitted = summary.omitted.within_limits_add(1),
    }

    Ok(())
  }

  pub fn snapshot(&mut self) -> Result<InteractionSnapshot, Never> {
    let mut snapshot = self.snapshot;

    match snapshot.omitted {
      0 => {
        let Ok(distribution) = distribution(&mut self.samples);
        snapshot.latency = distribution;
      }
      1.. => {}
    }

    Ok(snapshot)
  }
}

fn distribution(samples: &mut [Duration]) -> Result<Option<Distribution>, Never> {
  samples.sort_unstable();
  let Ok(count) = fixed_index(samples.len());
  let rank = |percent: u64| {
    let order = count.within_limits_multiply(percent).div_ceil(100);
    let Ok(offset) = index(order.within_limits_subtract(1));
    samples.get(offset).copied()
  };

  let percentiles = || {
    let p50 = rank(50)?;
    let p95 = rank(95)?;
    let p99 = rank(99)?;
    let worst = samples.last().copied()?;
    Some(Distribution {
      p50,
      p95,
      p99,
      worst,
    })
  };
  Ok(percentiles())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_sample_counts_and_one_nanosecond_matters() {
    let Ok(mut budget) = InteractionBudget::new(101);

    for ns in (1_u64..=100).rev() {
      let Ok(()) = budget.record(Duration::from_micros(ns.within_limits_multiply(10)));
    }

    let Ok(before) = budget.snapshot();
    assert_eq!(before.goal(), Ok(Goal::Met));
    assert_eq!(
      before.latency,
      Some(Distribution {
        p50: Duration::from_micros(500),
        p95: Duration::from_micros(950),
        p99: Duration::from_micros(990),
        worst: Duration::from_millis(1),
      })
    );
    let Ok(()) = budget.record(Duration::from_nanos(1_000_001));
    let Ok(after) = budget.snapshot();
    let Ok(change) = before.compare(&after);
    assert_eq!(change.map(|delta| delta.worst_ns), Some(-1));
    assert_eq!(
      (after.measured, after.over, after.goal()),
      (101, 1, Ok(Goal::Missed))
    );
  }

  #[test]
  fn gaps_cannot_pass_or_bias_the_tail() {
    let Ok(mut budget) = InteractionBudget::new(1);
    let Ok(empty) = budget.snapshot();
    assert_eq!(empty.goal(), Ok(Goal::Incomplete));
    let Ok(()) = budget.observe(Duration::from_secs(2), Duration::ZERO);
    let Ok(()) = budget.record(Duration::ZERO);
    let Ok(()) = budget.record(Duration::ZERO);
    let Ok(result) = budget.snapshot();
    assert_eq!(
      (result.invalid, result.omitted, result.latency),
      (1, 1, None)
    );
    assert_eq!(result.goal(), Ok(Goal::Incomplete));
  }
}
