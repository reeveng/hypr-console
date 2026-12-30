#![cfg(feature = "host")]

use console_core_effect::async_effect::DriveError;
use console_core_effect::{Cause, Effect, Exit, Runtime, Schedule};
use console_core_iteration::reject::Reject;
use console_core_time::Duration;
use console_core_tracing::Phase;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_single_advance_visits_every_retry_and_records_each_attempt()
-> Result<(), Box<dyn std::error::Error>> {
  let (record, receiver) = mpsc::sync_channel(16);
  let Ok(runtime) = Runtime::default().with_recorder(move |observation| {
    assert_eq!(record.try_send(observation), Ok(()));
  });
  let count = AtomicU32::new(0);
  let Ok(schedule) = Schedule::spaced(SECOND);
  let request =
    Effect::from_sync(
      |counter: &AtomicU32| match counter.fetch_add(1, Ordering::SeqCst) {
        0 | 1 => Err("offline"),
        _ => Ok(()),
      },
    )
    .with_span("attempt")
    .retry(schedule)
    .with_span("request");
  let Ok(mut driver) = runtime.test_driver(request, count, 64);
  driver.advance_by(Duration::from_secs(5))?;
  assert!(matches!(driver.exit(), Ok(Some(Exit::Success(())))));
  let events = receiver.try_iter().collect::<Vec<_>>();
  let [root, children @ .., done] = <&[_; 12]>::try_from(events.as_slice())?;
  assert_eq!(root.span.parent, None);
  assert_eq!(done.span, root.span);
  assert_eq!(done.at, Duration::from_secs(2));
  assert_eq!(
    done.phase,
    Phase::Finished {
      duration: Duration::from_secs(2)
    }
  );
  assert!(
    children
      .iter()
      .all(|event| event.span.parent == Some(root.span.id))
  );
  let starts = events.iter().reject(|event| event.phase != Phase::Started);
  assert!(
    starts
      .map(|event| (event.span.name, event.at.as_secs()))
      .eq([
        ("request", 0),
        ("attempt", 0),
        ("schedule.wait", 0),
        ("attempt", 1),
        ("schedule.wait", 1),
        ("attempt", 2)
      ])
  );
  assert_eq!(driver.elapsed(), Ok(Duration::from_secs(5)));
  Ok(())
}

#[test]
fn interrupted_sleep_is_removed_and_the_finalizer_keeps_its_parent()
-> Result<(), Box<dyn std::error::Error>> {
  let (send, received) = mpsc::sync_channel(8);
  let Ok(runtime) = Runtime::default().with_recorder(move |event| {
    assert_eq!(send.try_send(event), Ok(()));
  });
  let program = Effect::<(), ()>::sleep(Duration::from_secs(60))
    .ensuring(Effect::sleep(SECOND).with_span("cleanup"))
    .with_span("parent");
  let Ok(mut driver) = runtime.test_driver(program, (), 32);
  driver.run_until_idle()?;
  driver.interrupt()?;
  let cleanup = driver.advance_to_next_deadline()?;
  assert_eq!(cleanup, Some(SECOND));
  let after_cleanup = driver.advance_to_next_deadline()?;
  assert_eq!(after_cleanup, None);
  assert!(matches!(
    driver.exit(),
    Ok(Some(Exit::Failure(Cause::Interrupt)))
  ));
  let recorded = received.try_iter().collect::<Vec<_>>();
  let [outer, inner, released, ended] = <&[_; 4]>::try_from(recorded.as_slice())?;
  assert_eq!(inner.span.parent, Some(outer.span.id));
  assert_eq!(released.span, inner.span);
  assert_eq!(ended.span, outer.span);
  Ok(())
}

#[test]
fn a_runaway_schedule_exhausts_one_budget_across_deadlines() -> Result<(), DriveError> {
  let Ok(schedule) = Schedule::spaced(SECOND);
  let program = Effect::<(), ()>::succeed(()).repeat(schedule);
  let Ok(mut driver) = Runtime::default().test_driver(program, (), 10);
  assert_eq!(
    driver.advance_by(Duration::from_secs(100)),
    Err(DriveError::PollLimit)
  );
  driver.interrupt()?;
  assert!(matches!(
    driver.exit(),
    Ok(Some(Exit::Failure(Cause::Interrupt)))
  ));
  Ok(())
}

#[test]
fn abandoning_a_parked_root_drives_virtual_cleanup_once() -> Result<(), DriveError> {
  let (send, received) = mpsc::sync_channel(2);
  let cleanup = Effect::sleep(SECOND).and_then(move |()| {
    let signal = send.clone();
    Effect::from_sync(move |_| signal.try_send(()).map_err(|_| ()))
  });
  let work = Effect::<(), ()>::sleep(Duration::from_secs(60)).ensuring(cleanup);
  let Ok(mut driver) = Runtime::default().test_driver(work, (), 32);
  driver.run_until_idle()?;
  drop(driver);
  assert_eq!(received.try_iter().count(), 1);
  Ok(())
}
