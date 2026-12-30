//! Measure completed portable operations without changing the result.

#![no_std]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsAdd;
use console_core_state_machine::{Never, portable::Effect};
use console_core_time::Duration;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Outcomes {
  pub succeeded: u64,
  pub failed: u64,
}

impl Outcomes {
  #[must_use = "this effect does nothing until it is run"]
  pub fn measure<A, E, R: ?Sized>(&mut self, work: impl Effect<A, E, R>) -> impl Effect<A, E, R> {
    move |provider: &mut R| {
      let reply = work.run(provider);
      let count = match &reply {
        Ok(_) => &mut self.succeeded,
        Err(_reported_to_caller) => &mut self.failed,
      };
      *count = count.within_limits_add(1);
      reply
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  Success,
  Failure,
  Interrupted,
  Defect,
  Combined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
  pub name: &'static str,
  pub outcome: Outcome,
  pub duration: Duration,
  pub span: Option<u64>,
}

#[derive(Default, Debug)]
pub struct Distribution {
  pub counts: Outcomes,
  pub latest: Duration,
  pub maximum: Duration,
  pub buckets: [u64; 4],
}

impl Distribution {
  fn bucket(&mut self, duration: Duration) -> Result<&mut u64, Never> {
    let [fast, medium, slow, long] = &mut self.buckets;
    Ok(match duration.as_millis() {
      0 => fast,
      1..=9 => medium,
      10..=999 => slow,
      1000.. => long,
    })
  }

  #[doc = "Bucket durations below 1 ms, 10 ms, one second, and all longer durations."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn observe(sample: Sample) -> impl Effect<(), Never, Self> {
    move |values: &mut Self| {
      let count = match sample.outcome {
        Outcome::Success => &mut values.counts.succeeded,
        Outcome::Failure | Outcome::Interrupted | Outcome::Defect | Outcome::Combined => {
          &mut values.counts.failed
        }
      };
      *count = count.within_limits_add(1);
      values.latest = sample.duration;
      values.maximum = values.maximum.max(sample.duration);
      let Ok(bucket) = values.bucket(sample.duration);
      *bucket = bucket.within_limits_add(1);
      Ok(())
    }
  }
}
