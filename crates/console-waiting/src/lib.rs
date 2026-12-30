//! Waiting for a thing rather than for a number of seconds.
//!
//! EXPLICIT021 forbids `thread::sleep`, and the objection it makes is not
//! that time may never pass: it is that a duration is a poor name for what is
//! being waited for. A window is drawn, a child has exited, a lock is free, a
//! charger is plugged in -- each of those can be asked, and asking is right on
//! every machine, where a number is right only on the one it was measured on.
//! A sleep long enough for the slowest machine is a check that wastes the same
//! seconds on every other one, and one short enough to be quick is a check
//! that goes red for a reason that is not the feature.
//!
//! So the loop that asks is written once, here, and everything that waits
//! calls it. That is the same argument `console-core-effect-reconnect` makes about
//! backoff: how long a handheld waits before it wakes to ask again is one
//! decision, and twenty copies of it is twenty answers waiting to disagree.
//!
//! **This crate holds the one sleep the rule allows for this reason.** Between
//! two asks about something nothing will announce, a thread has to stop, and
//! the only alternatives are a spin that heats a handheld in your hands and a
//! subscription the far end does not offer. Every other sleep left in the tree
//! is one where the elapsing is itself the thing being asked for -- a button
//! held down long enough for a compositor to see it, a note shown for a
//! moment, a backoff between two attempts -- and each of those says so at its
//! own site.
//!
//! **Each of the two has a second spelling that is handed what it asks with.**
//! A question about a child, or a lock file, or anything else reached through
//! a `&mut`, cannot be asked by a closure that was given nothing: what it
//! needs can only arrive by capture, and a closure that captured it holds the
//! permission to write it for as long as it lives, which is EXPLICIT047's
//! whole complaint. So `until_handed` and `found_handed` take the thing and
//! hand it to the question at every ask, which is EXPLICIT044's sentence about
//! a function said about a closure, and what `Device::until` has done with the
//! stage since it was written. The loop is written once, in `found_handed`,
//! and the other three are that loop with the answer said differently.
//!
//! What it does not do is decide the patience. How long is worth waiting for
//! is a question about the thing, and the caller is the only one who knows it:
//! a lock is milliseconds and a nested compositor is twenty seconds. What is
//! shared is the shape -- ask, and ask again, and say which of the two ways it
//! ended -- and `Outcome` is that answer said out loud, so a caller that runs
//! out of patience cannot mistake it for one that got what it came for.
//!
//! The waiting effects run against a `Clock`. Host callers use `LiveClock`,
//! and tests can supply a `TestClock` to exercise a twenty-second schedule
//! without waiting twenty seconds.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(any(feature = "std", test))]
extern crate std;

pub mod clock;
pub mod control;
mod polling;

pub use console_core_schedules::Schedule;

use clock::Clock;
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
pub use console_core_state_machine::portable::Effect;

fn drive<M: SingleEffectMachine, C: Clock, Subject>(
  input: &M::Input,
  clock: &mut C,
  handed: &mut Subject,
  perform: impl Fn(&mut C, &mut Subject, M::Effect) -> M::Request,
) -> Result<M::State, Endless> {
  let Ok(started) = M::initialize(input, None);
  iterate((started, clock, handed), |(turn, timer, subject)| {
    let effect = match turn.effect {
      Some(effect) => effect,
      None => return Ok(Step::Halt(turn.state)),
    };
    let observation = perform(timer, subject, effect);
    let Ok(next) = M::handle(turn.state, observation);

    Ok(Step::Again((next, timer, subject)))
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
  Yes,
  NotYet,
}

impl From<bool> for Ready {
  fn from(ready: bool) -> Self {
    match ready {
      true => Self::Yes,
      false => Self::NotYet,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Happened,
  RanOut,
}

impl Ready {
  pub fn flipped(self) -> Result<Ready, Never> {
    Ok(match self {
      Ready::Yes => Ready::NotYet,
      Ready::NotYet => Ready::Yes,
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn until<TimeSource: Clock>(
  patience: Schedule,
  mut ask: impl FnMut() -> Result<Ready, Never>,
) -> impl Effect<Outcome, Never, TimeSource> {
  move |clock: &mut TimeSource| until_handed(patience, &mut ask, |question| question()).run(clock)
}

#[must_use = "this effect does nothing until it is run"]
pub fn until_some<TimeSource: Clock, Value>(
  patience: Schedule,
  mut look: impl FnMut() -> Result<Option<Value>, Never>,
) -> impl Effect<Option<Value>, Never, TimeSource> {
  move |clock: &mut TimeSource| {
    until_some_handed(patience, &mut look, |question| question()).run(clock)
  }
}

pub fn until_handed<TimeSource: Clock, Subject>(
  patience: Schedule,
  handed: &mut Subject,
  ask: impl Fn(&mut Subject) -> Result<Ready, Never>,
) -> impl Effect<Outcome, Never, TimeSource> {
  move |clock: &mut TimeSource| {
    let Ok(found) = until_some_handed(patience, handed, |subject| {
      let Ok(seen) = ask(subject);

      Ok(match seen {
        Ready::Yes => Some(Outcome::Happened),
        Ready::NotYet => None,
      })
    })
    .run(clock);

    Ok(match found {
      Some(outcome) => outcome,
      None => Outcome::RanOut,
    })
  }
}

pub fn until_some_handed<TimeSource: Clock, Subject, Value>(
  patience: Schedule,
  handed: &mut Subject,
  look: impl Fn(&mut Subject) -> Result<Option<Value>, Never>,
) -> impl Effect<Option<Value>, Never, TimeSource> {
  until_some_handed_result(patience, handed, look)
}

pub fn until_some_handed_result<TimeSource: Clock, Subject, Value, Failure>(
  patience: Schedule,
  handed: &mut Subject,
  look: impl Fn(&mut Subject) -> Result<Option<Value>, Failure>,
) -> impl Effect<Option<Value>, Failure, TimeSource> {
  move |clock: &mut TimeSource| polling::wait(clock, patience, handed, look)
}

#[doc = "Confirm a change already submitted to the device. Only observations repeat. Return the confirming sample, None at timeout, or the first observation or comparison error (for example a disconnected target)."]
pub fn confirm<TimeSource: Clock, Subject, Target, Sample, Failure>(
  patience: Schedule,
  handed: &mut Subject,
  desired: Target,
  observe: impl Fn(&mut Subject) -> Result<Sample, Failure>,
  agrees: impl Fn(&Target, &Sample) -> Result<Ready, Failure>,
) -> impl Effect<Option<Sample>, Failure, TimeSource> {
  until_some_handed_result(patience, handed, move |subject| {
    let sample = observe(subject)?;
    let agreement = agrees(&desired, &sample)?;
    Ok(match agreement {
      Ready::Yes => Some(sample),
      Ready::NotYet => None,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::{string::String, vec, vec::Vec};
  use clock::TestClock;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_time::{Duration, DurationArithmetic};
  use core::cell::Cell;

  #[test]
  fn confirmation_returns_the_actual_sample_and_stops_on_faults() {
    let Ok(schedule) = Schedule::asking_every(Duration::from_secs(2), Duration::from_secs(1));

    for (target, outcome, expected_reads) in
      [(2, Ok(Some(2)), 2), (4, Ok(None), 3), (0, Err("gone"), 1)]
    {
      let mut reads = 0_u32;
      let effect = confirm(
        schedule,
        &mut reads,
        target,
        |count| {
          *count = count.within_limits_add(1);
          Ok(*count)
        },
        |wanted, sample| match wanted {
          0 => Err("gone"),
          _ => Ok(Ready::from(sample == wanted)),
        },
      );
      assert_eq!(effect.run(&mut TestClock::default()), outcome);
      assert_eq!(reads, expected_reads);
    }
  }

  #[cfg(feature = "std")]
  #[test]
  fn a_thing_that_is_already_there_is_not_waited_for() {
    let Ok(began) = clock::SystemMonotonicClock::observe();
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(30), Duration::from_secs(30));
    let Ok(waited) = clock::LiveClock::run(until(patience, || Ok(Ready::Yes)));

    assert_eq!(waited, Outcome::Happened);
    let Ok(elapsed) = clock::SystemMonotonicClock::elapsed_since(began);
    assert!(elapsed < Duration::from_secs(1), "it slept before it asked");
  }

  #[cfg(feature = "std")]
  #[test]
  fn a_thing_that_never_comes_runs_out_and_says_so() {
    let Ok(patience) =
      Schedule::asking_every(Duration::from_millis(30), Duration::from_millis(5));
    let Ok(waited) = clock::LiveClock::run(until(patience, || Ok(Ready::NotYet)));

    assert_eq!(waited, Outcome::RanOut);
  }

  #[test]
  fn a_patience_of_twenty_seconds_is_asked_every_time_it_would_have_been() {
    let mut clock = TestClock::default();
    let mut asks = 0_u32;
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(20), Duration::from_millis(50));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut asks, |count| {
        *count = (*count).within_limits_add(1);

        Ok(None::<()>)
      }),
      &mut clock,
    );

    assert_eq!(found, None);
    assert_eq!(
      asks, 401,
      "a look at the start and one after every gap, the last of them at twenty seconds"
    );
    assert_eq!(clock.paused.len(), 400);
    assert_eq!(clock.elapsed, Duration::from_secs(20));
  }

  #[test]
  fn a_thing_that_arrives_part_way_through_is_met() {
    let mut clock = TestClock::default();
    let mut asks = 0_u32;
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(10), Duration::from_secs(1));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut asks, |count| {
        *count = (*count).within_limits_add(1);

        Ok(
          match ::core::cmp::PartialOrd::partial_cmp(&(*count), &(3)) {
            Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => Some(()),
            Some(::core::cmp::Ordering::Less) | None => None,
          },
        )
      }),
      &mut clock,
    );

    assert_eq!(found, Some(()));
    assert_eq!(asks, 3);
    assert_eq!(
      clock.paused,
      vec![Duration::from_secs(1), Duration::from_secs(1)],
      "it stopped waiting when it was met"
    );
  }

  #[test]
  fn the_last_pause_stops_at_the_deadline() {
    let mut clock = TestClock::default();
    let Ok(patience) =
      Schedule::asking_every(Duration::from_millis(75), Duration::from_millis(50));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut (), |()| Ok(None::<()>)),
      &mut clock,
    );

    assert_eq!(found, None);
    assert_eq!(clock.elapsed, Duration::from_millis(75));
    assert_eq!(
      clock.paused,
      vec![Duration::from_millis(50), Duration::from_millis(25)]
    );
  }

  struct QueryClock<'a> {
    elapsed: &'a Cell<Duration>,
    paused: Vec<Duration>,
  }

  impl Clock for QueryClock<'_> {
    fn elapsed(&self) -> Result<Duration, Never> {
      Ok(self.elapsed.get())
    }

    fn pause(&mut self, gap: Duration) -> Result<(), Never> {
      self.paused.push(gap);
      self.elapsed.set(self.elapsed.get().within_limits_add(gap));

      Ok(())
    }
  }

  #[test]
  fn a_slow_pending_query_spends_the_patience_without_an_extra_pause() {
    let elapsed = Cell::new(Duration::ZERO);
    let mut clock = QueryClock {
      elapsed: &elapsed,
      paused: Vec::new(),
    };
    let Ok(patience) = Schedule::of(Duration::from_secs(1));
    let mut handed = (&elapsed, 0_u32);
    let found = Effect::run(
      until_some_handed_result(patience, &mut handed, |(measured, asks)| {
        measured.set(measured.get().within_limits_add(Duration::from_secs(2)));
        *asks = asks.within_limits_add(1);

        Ok::<Option<()>, u32>(None)
      }),
      &mut clock,
    );

    assert_eq!(found, Ok(None));
    assert_eq!(handed.1, 1);
    assert!(clock.paused.is_empty());
  }

  #[test]
  fn the_patience_that_runs_out_still_asked_once() {
    let mut clock = TestClock::default();
    let mut asks = 0_u32;
    let Ok(patience) = Schedule::asking_every(Duration::from_millis(0), Duration::from_secs(30));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut asks, |count| {
        *count = (*count).within_limits_add(1);

        Ok(None::<()>)
      }),
      &mut clock,
    );

    assert_eq!(found, None);
    assert_eq!(asks, 1, "a patience of nothing at all still gets one look");
    assert_eq!(clock.paused, Vec::<Duration>::new(), "and no gap after it");
  }

  #[test]
  fn a_wait_is_measured_from_when_it_began_on_a_clock_that_was_already_running() {
    let mut clock = TestClock::default();
    let Ok(()) = clock.adjust(Duration::from_secs(600));
    let mut asks = 0_u32;
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(1), Duration::from_millis(500));
    let Ok(_found) = Effect::run(
      until_some_handed(patience, &mut asks, |count| {
        *count = (*count).within_limits_add(1);

        Ok(None::<()>)
      }),
      &mut clock,
    );

    assert_eq!(
      asks, 3,
      "ten minutes on the clock before the wait is not ten minutes of patience spent"
    );
  }

  #[cfg(feature = "std")]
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
  fn nothing_found_is_nothing_rather_than_a_wait_that_looked_like_one() {
    let mut clock = TestClock::default();
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(20), Duration::from_secs(5));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut (), |()| Ok(None::<u8>)),
      &mut clock,
    );

    assert_eq!(found, None);
  }

  #[cfg(feature = "std")]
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

  #[test]
  fn a_look_brings_back_what_it_found_and_what_it_was_handed() {
    let mut clock = TestClock::default();
    let mut said = String::new();
    let Ok(patience) = Schedule::asking_every(Duration::from_secs(20), Duration::from_secs(5));
    let Ok(found) = Effect::run(
      until_some_handed(patience, &mut said, |written| {
        written.push('.');

        Ok(match written.len().cmp(&2) {
          ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => Some(written.clone()),
          ::core::cmp::Ordering::Less => None,
        })
      }),
      &mut clock,
    );

    assert_eq!(found.as_deref(), Some(".."));
    assert_eq!(said, "..");
  }

  #[test]
  fn a_thing_being_gone_is_the_other_side_of_it_being_there() {
    let Ok(gone) = Ready::Yes.flipped();
    let Ok(there) = Ready::NotYet.flipped();

    assert_eq!(gone, Ready::NotYet);
    assert_eq!(there, Ready::Yes);
  }
}
