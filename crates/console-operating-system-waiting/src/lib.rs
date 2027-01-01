//! Provide a system clock to the portable polling machines.
#![forbid(unsafe_code)]

pub mod clock;
pub use console_core_waiting::*;

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::Duration;
  use core::cell::Cell;
  #[test]
  fn a_thing_that_is_already_there_is_not_waited_for() {
    let Ok(began) = clock::SystemMonotonicClock::observe();
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(30), Duration::from_secs(30));
    let Ok(waited) = clock::LiveClock::run(until(patience, || Ok(Ready::Yes)));

    assert_eq!(waited, Outcome::Happened);
    let Ok(elapsed) = clock::SystemMonotonicClock::elapsed_since(began);
    assert!(elapsed < Duration::from_secs(1), "it slept before it asked");
  }
  #[test]
  fn a_thing_that_never_comes_runs_out_and_says_so() {
    let Ok(patience) =
      Schedule::asking_every(Duration::from_millis(30), Duration::from_millis(5));
    let Ok(waited) = clock::LiveClock::run(until(patience, || Ok(Ready::NotYet)));

    assert_eq!(waited, Outcome::RanOut);
  }
  #[test]
  fn what_was_looked_for_comes_back_with_it() {
    let asks = Cell::new(0_u32);
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(10), Duration::from_millis(1));
    let Ok(found) = clock::LiveClock::run(until_some(patience, || {
      asks.set(asks.get().within_limits_add(1));

      Ok(
        match ::core::cmp::PartialOrd::partial_cmp(&(asks.get()), &(2)) {
          Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Some("here"),
          Some(::core::cmp::Ordering::Less) | None => None,
        },
      )
    }));

    assert_eq!(found, Some("here"));
  }
  #[test]
  fn what_a_wait_was_handed_is_written_by_the_question_and_kept() {
    let mut asks = 0_u32;
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(10), Duration::from_millis(1));
    let Ok(waited) = clock::LiveClock::run(until_handed(patience, &mut asks, |count| {
      *count = (*count).within_limits_add(1);

      Ok(
        match ::core::cmp::PartialOrd::partial_cmp(&(*count), &(3)) {
          Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Ready::Yes,
          Some(::core::cmp::Ordering::Less) | None => Ready::NotYet,
        },
      )
    }));

    assert_eq!(waited, Outcome::Happened);
    assert_eq!(asks, 3, "the question was handed the same count every time");
  }
}
