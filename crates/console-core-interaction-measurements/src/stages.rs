//! One observation per verified response. Never add percentiles from separate clicks.
use super::{BudgetOutcome, EndToEndFeedback, InteractionBudget, InteractionSnapshot};
use alloc::collections::TryReserveError;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_time::Duration;
use core::fmt;

struct Stage {
  name: &'static str,
  budget: InteractionBudget,
  over_1ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageSnapshot {
  pub name: &'static str,
  pub target: InteractionSnapshot,
  pub over_1ms: u64,
}

impl fmt::Display for StageSnapshot {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let summary = self.target;
    write!(
      out,
      "{} n={} target_us={} over_target={} over_1ms={} omitted={}",
      self.name,
      summary.measured,
      summary.deadline.as_micros(),
      summary.over,
      self.over_1ms,
      summary.omitted
    )?;

    match summary.latency {
      Some(times) => write!(
        out,
        " p50_ns={} p95_ns={} p99_ns={} max_ns={}",
        times.p50.as_nanos(),
        times.p95.as_nanos(),
        times.p99.as_nanos(),
        times.worst.as_nanos()
      ),
      None => out.write_str(" incomplete"),
    }
  }
}

pub struct FeedbackBudget([Stage; 4]);

impl FeedbackBudget {
  pub fn new(samples: u32) -> Result<Self, TryReserveError> {
    let stage = |name, micros| -> Result<Stage, TryReserveError> {
      let budget = InteractionBudget::reserve(samples, Duration::from_micros(micros))?;
      Ok(Stage {
        name,
        budget,
        over_1ms: 0,
      })
    };
    let delivery = stage("input->dispatch", 50)?;
    let client = stage("dispatch->commit", 200)?;
    let output = stage("commit->host pixel", 200)?;
    let total = stage("input->host pixel", 500)?;
    Ok(Self([delivery, client, output, total]))
  }

  pub fn record(&mut self, feedback: EndToEndFeedback) -> Result<(), Never> {
    let Ok(total) = feedback.total();
    let times = [
      feedback.delivery,
      feedback.client,
      feedback.compositing,
      total,
    ];

    for (stage, elapsed) in self.0.iter_mut().zip(times) {
      let Ok(()) = stage.budget.record(elapsed);
      let Ok(outcome) = BudgetOutcome::input(elapsed);

      match outcome {
        BudgetOutcome::WithinBudget => {}
        BudgetOutcome::OverBudget => stage.over_1ms = stage.over_1ms.within_limits_add(1),
      }
    }

    Ok(())
  }

  pub fn finish(self) -> Result<[StageSnapshot; 4], Never> {
    Ok(self.0.map(|mut stage| {
      let Ok(target) = stage.budget.snapshot();
      StageSnapshot {
        name: stage.name,
        target,
        over_1ms: stage.over_1ms,
      }
    }))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::FeedbackTimestamps;

  #[test]
  fn stage_targets_and_the_outer_deadline_are_independent() -> Result<(), TryReserveError> {
    let mut budget = FeedbackBudget::new(5)?;

    for [delivery, client, compositing] in [
      [50_000, 200_000, 200_000],
      [50_001, 249_999, 200_000],
      [50_000, 250_000, 200_001],
      [0, 0, 1_000_000],
      [1_000_001, 0, 0],
    ] {
      let Ok(()) = budget.record(EndToEndFeedback {
        delivery: Duration::from_nanos(delivery),
        client: Duration::from_nanos(client),
        compositing: Duration::from_nanos(compositing),
      });
    }

    let Ok(rows) = budget.finish();
    assert_eq!(rows.map(|row| row.target.over), [2, 2, 2, 3]);
    assert_eq!(rows.map(|row| row.over_1ms), [1, 0, 0, 1]);
    let [_, _, _, total] = rows;
    assert_eq!(
      total.target.latency.map(|d| d.p50),
      Some(Duration::from_nanos(500_001))
    );
    Ok(())
  }

  #[test]
  fn reversed_stamps_cannot_supply_a_partial_click() {
    for [input, dispatched, committed, output] in [[2, 1, 3, 4], [1, 3, 2, 4], [1, 2, 4, 3]] {
      assert_eq!(
        EndToEndFeedback::from_timestamps(FeedbackTimestamps {
          input: Duration::from_nanos(input),
          dispatched: Duration::from_nanos(dispatched),
          committed: Duration::from_nanos(committed),
          output: Duration::from_nanos(output),
        }),
        Ok(None)
      );
    }
  }
}
