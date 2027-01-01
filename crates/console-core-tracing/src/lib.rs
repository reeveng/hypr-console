//! Timed spans for an operation or a nested part of it.
//!
//! A caller supplies a clock and a recorder. Related spans use the same clock
//! and can name a parent ID. Timestamps are elapsed time since that clock
//! started, so they remain comparable even if the system wall clock changes.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use console_core_time::{Duration, DurationArithmetic};

use console_core_never::Never;
use console_core_waiting::clock::Clock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpanId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Descriptor {
  pub name: &'static str,
  pub id: SpanId,
  pub parent: Option<SpanId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
  Started,
  Finished { duration: Duration },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
  pub span: Descriptor,
  pub at: Duration,
  pub phase: Phase,
}

#[doc = "Only elapsed time is needed. An asynchronous clock cannot block to pause."]
pub trait Timeline {
  fn timestamp(&self) -> Result<Duration, Never>;
}

impl<C: Clock> Timeline for C {
  fn timestamp(&self) -> Result<Duration, Never> {
    self.elapsed()
  }
}

pub struct Span<'clock, C: Timeline, R: Fn(Observation)> {
  clock: &'clock C,
  record: R,
  description: Descriptor,
  began: Duration,
}

impl<'clock, C: Timeline, R: Fn(Observation)> Span<'clock, C, R> {
  pub fn id(&self) -> Result<SpanId, Never> {
    Ok(self.description.id)
  }

  pub fn started(clock: &'clock C, record: R, description: Descriptor) -> Result<Self, Never> {
    let Ok(began) = clock.timestamp();
    record(Observation {
      span: description,
      at: began,
      phase: Phase::Started,
    });

    Ok(Self {
      clock,
      record,
      description,
      began,
    })
  }
}

impl<C: Timeline, R: Fn(Observation)> Drop for Span<'_, C, R> {
  fn drop(&mut self) {
    let Ok(at) = self.clock.timestamp();
    let duration = at.within_limits_subtract(self.began);
    (self.record)(Observation {
      span: self.description,
      at,
      phase: Phase::Finished { duration },
    });
  }
}

#[cfg(feature = "logging")]
pub fn log(observation: Observation) -> Result<(), Never> {
  let Observation { span, at, phase } = observation;
  console_core_logging::info!(
    "{} span={:?} parent={:?} at={at:?} {phase:?}",
    span.name,
    span.id,
    span.parent,
  );

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use core::cell::Cell;

  #[derive(Default)]
  struct TestClock(Cell<Duration>);

  impl Clock for TestClock {
    fn elapsed(&self) -> Result<Duration, Never> {
      Ok(self.0.get())
    }

    fn pause(&mut self, gap: Duration) -> Result<(), Never> {
      self.0.set(self.0.get().within_limits_add(gap));

      Ok(())
    }
  }

  #[test]
  fn nested_spans_share_a_timestamp_origin_and_record_parentage() {
    let clock = TestClock::default();
    let recorded = Cell::new(Vec::new());
    let record = |observation| {
      let mut observations = recorded.take();
      observations.push(observation);
      recorded.set(observations);
    };
    let outer = Descriptor {
      name: "request",
      id: SpanId(1),
      parent: None,
    };
    let inner = Descriptor {
      name: "decode",
      id: SpanId(2),
      parent: Some(outer.id),
    };
    let two = Duration::from_millis(2);
    let five = Duration::from_millis(5);

    let Ok(request) = Span::started(&clock, record, outer);
    clock.0.set(two);
    let Ok(decode) = Span::started(&clock, record, inner);
    clock.0.set(five);
    drop(decode);
    drop(request);

    assert_eq!(
      recorded.into_inner(),
      [
        Observation {
          span: outer,
          at: Duration::ZERO,
          phase: Phase::Started
        },
        Observation {
          span: inner,
          at: two,
          phase: Phase::Started
        },
        Observation {
          span: inner,
          at: five,
          phase: Phase::Finished {
            duration: Duration::from_millis(3)
          },
        },
        Observation {
          span: outer,
          at: five,
          phase: Phase::Finished { duration: five }
        },
      ]
    );
  }
}
