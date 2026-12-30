use console_core_effect::{
  Policy, Schedule,
  portable::{Effect, Never},
  random,
  schedules::{Cursor, Decision, Elapsed},
};
use console_core_time::Duration;

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn scheduling_combinations_use_fresh_cursors() {
  let Ok(short) = Schedule::spaced(SECOND);
  let Ok(long) = Schedule::spaced(Duration::from_secs(3));
  let Ok(one) = short.times(1);
  let Ok(two) = long.times(2);
  let Ok(either) = one.union(two);
  let Ok(both) = one.intersect(two);
  let Ok(stages) = one.and_then(two);
  let Ok(union) = either.intervals();
  let Ok(intersection) = both.intervals();
  let Ok(sequence) = stages.intervals();
  assert!(union.map(|d| d.as_secs()).eq([1, 3]));
  assert!(intersection.map(|d| d.as_secs()).eq([3]));
  assert!(sequence.map(|d| d.as_secs()).eq([1, 3, 3]));
  let Ok(fixed) = Schedule::fixed(SECOND);
  let Ok(mut cursor) = fixed.begin();
  let elapsed = Elapsed {
    total: SECOND,
    this_try: Duration::from_millis(750),
  };
  assert_eq!(
    cursor.advance(elapsed),
    Ok(Decision::Continue(Duration::from_millis(250)))
  );
  assert_eq!(
    cursor.advance(Elapsed {
      this_try: SECOND,
      ..elapsed
    }),
    Ok(Decision::Continue(Duration::ZERO))
  );
}

#[test]
fn jitter_draws_once_from_a_bounded_provider() {
  struct Samples;

  impl random::Randomness for Samples {
    type Error = Never;

    fn fill(&mut self, bytes: &mut [u8]) -> Result<(), Never> {
      bytes.fill(128);
      Ok(())
    }
  }

  let Ok(spaced) = Schedule::spaced(SECOND);
  let Ok(plan) = random::jittered::<2, _, _>(spaced).run(&mut Samples);
  let Ok(intervals) = plan.intervals();
  assert!(intervals.eq([Duration::from_millis(500); 2]));
}

#[cfg(feature = "host")]
mod hosted {
  use super::{Policy, SECOND, Schedule};
  use console_core_effect::{Cause, Effect, Exit, Runtime, async_effect::DriveError};
  use console_core_time::Duration;
  use std::sync::atomic::{AtomicU32, Ordering};

  #[test]
  fn a_delayed_first_attempt_may_be_cancelled_before_any_work() -> Result<(), DriveError> {
    let Ok(spaced) = Schedule::spaced(SECOND);
    let Ok(one) = spaced.times(1);
    let job = Effect::<_, &'static str>::fail(|| "ran early")
      .map(|_: ()| ())
      .schedule(one);
    let Ok(mut driver) = Runtime::default().test_driver(job, (), 8);
    driver.run_until_idle()?;
    assert!(matches!(driver.exit(), Ok(None)));
    driver.interrupt()?;
    assert!(matches!(
      driver.exit(),
      Ok(Some(Exit::Failure(Cause::Interrupt)))
    ));
    Ok(())
  }

  #[test]
  fn zero_recurrences_still_allow_one_immediate_attempt() {
    let Ok(zero) = Schedule::recurs(0);
    let job = Effect::<_, ()>::succeed(4);
    let runtime = Runtime::default();
    assert!(matches!(
      runtime.run(job.clone().repeat(zero), ()),
      Exit::Success(4)
    ));
    assert!(matches!(
      runtime.run(job.schedule(zero), ()),
      Exit::Success(None)
    ));
  }

  #[test]
  fn elapsed_time_and_the_most_recent_delay_reach_recovery() -> Result<(), DriveError> {
    let Ok(spaced) = Schedule::spaced(SECOND);
    let job =
      Effect::from_sync(
        |counter: &AtomicU32| match counter.fetch_add(1, Ordering::SeqCst) {
          0 => Ok(1),
          _ => Err("offline"),
        },
      )
      .repeat_or_else(spaced, |error, history| {
        assert_eq!(error, "offline");
        assert_eq!(history.completed, 1);
        assert_eq!(history.last_delay, Some(SECOND));
        assert_eq!(history.elapsed, SECOND);
        Effect::succeed(7)
      });
    let Ok(mut driver) = Runtime::default().test_driver(job, AtomicU32::new(0), 16);
    driver.advance_by(SECOND)?;
    assert!(matches!(driver.exit(), Ok(Some(Exit::Success(7)))));
    Ok(())
  }

  #[test]
  fn count_and_predicate_stop_repetition_at_the_earlier_limit() -> Result<(), DriveError> {
    let Ok(spaced) = Schedule::spaced(SECOND);
    let Ok(plan) = spaced.times(9);
    let job = Effect::<_, (), _>::from_sync(|counter: &AtomicU32| {
      Ok(counter.fetch_add(1, Ordering::SeqCst))
    })
    .repeat_until(plan, |count| *count == 2);
    let Ok(mut driver) = Runtime::default().test_driver(job, AtomicU32::new(0), 32);
    driver.advance_by(SECOND)?;
    assert!(matches!(driver.exit(), Ok(None)));
    driver.advance_by(SECOND)?;
    assert!(matches!(driver.exit(), Ok(Some(Exit::Success(2)))));
    let Ok(two) = spaced.times(2);
    let later = Effect::<_, (), _>::from_sync(|counter: &AtomicU32| {
      Ok(counter.fetch_add(1, Ordering::SeqCst))
    })
    .schedule(two);
    let Ok(mut clock) = Runtime::default().test_driver(later, AtomicU32::new(0), 32);
    clock.advance_by(SECOND)?;
    assert!(matches!(clock.exit(), Ok(None)));
    clock.advance_by(SECOND)?;
    assert!(matches!(clock.exit(), Ok(Some(Exit::Success(Some(1))))));
    assert_eq!(clock.elapsed(), Ok(Duration::from_secs(2)));
    Ok(())
  }
}
