use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect_hosted::budget::{Failure, Metered, WorkerBudget, call, copying};
use console_core_effect_hosted::portable::{Effect, try_fold};
use console_core_never::Never;
use core::cell::Cell;

#[derive(Debug, PartialEq, Eq)]
struct Full;

#[must_use]
fn write(input: &[u8]) -> impl Effect<(), Full, [u8; 3]> {
  move |buffer: &mut [u8; 3]| {
    let slot = buffer.get_mut(..input.len()).ok_or(Full)?;

    for (out, byte) in slot.iter_mut().zip(input) {
      *out = *byte;
    }

    Ok(())
  }
}

#[test]
fn refusal_precedes_construction_and_a_smaller_request_can_still_fit() {
  let built = Cell::new(0_u32);
  let make = |bytes| {
    built.set(built.get().within_limits_add(1));
    write(bytes)
  };
  let mut output = Metered {
    provider: [0; 3],
    calls_left: 1,
    copy_bytes_left: 2,
  };
  let oversized = copying(b"abc", make);
  assert_eq!(built.get(), 0);
  assert_eq!(oversized.run(&mut output), Err(Failure::CopyBytesExhausted));
  assert_eq!(built.get(), 0);
  assert_eq!(output.provider, [0; 3]);
  assert_eq!(copying(b"ab", make).run(&mut output), Ok(()));
  assert_eq!(output.provider, *b"ab\0");
  assert_eq!((output.calls_left, output.copy_bytes_left), (0, 0));
  assert_eq!(
    copying(b"c", make).run(&mut output),
    Err(Failure::CallsExhausted)
  );
  assert_eq!(built.get(), 1);
}

#[test]
fn the_allowance_is_shared_across_fold_steps_including_empty_copies() {
  let mut output = Metered {
    provider: [0; 3],
    calls_left: 3,
    copy_bytes_left: 6,
  };
  let inputs: [&[u8]; 4] = [b"abc", b"", b"d", b"e"];
  let writes = try_fold(inputs, (), |(), bytes| copying(bytes, write));
  assert_eq!(writes.run(&mut output), Err(Failure::CallsExhausted));
  assert_eq!(output.provider, *b"dbc");
  assert_eq!((output.calls_left, output.copy_bytes_left), (0, 2));
}

#[test]
fn a_failed_attempt_retains_the_provider_failure_and_spends_its_reservation() {
  let mut output = Metered {
    provider: [0; 3],
    calls_left: 2,
    copy_bytes_left: 4,
  };
  let attempted = copying(b"abcd", write).run(&mut output);
  assert_eq!(attempted, Err(Failure::Provider(Full)));
  assert_eq!((output.calls_left, output.copy_bytes_left), (1, 0));
  assert_eq!(
    copying(b"x", write).run(&mut output),
    Err(Failure::CopyBytesExhausted)
  );
}

#[test]
fn a_provider_call_without_a_copy_can_run_with_zero_bytes() {
  let mut counter = Metered {
    provider: 0_u32,
    calls_left: 1,
    copy_bytes_left: 0,
  };
  let count = |used: &mut u32| {
    *used = used.within_limits_add(1);
    Ok::<_, Never>(*used)
  };
  assert_eq!(call(count).run(&mut counter), Ok(1));
  assert_eq!(call(count).run(&mut counter), Err(Failure::CallsExhausted));
  assert_eq!(counter.provider, 1);
}

#[test]
fn snapshots_can_compare_a_whole_run_or_a_single_step_without_editing_the_work() {
  let samples = Cell::new(0_u32);
  let Ok(bytes) = WorkerBudget::new(
    |out: &[u8; 3]| {
      samples.set(samples.get().within_limits_add(1));
      Ok(*out)
    },
    |before, after| Ok((before, after)),
  );
  let mut output = [0; 3];
  let changed = Cell::new(None);
  let measured = bytes.measure(write(b"ab"), |pair| {
    changed.set(Some(pair));
    Ok(())
  });
  assert_eq!(samples.get(), 0);
  let Ok(start) = bytes.snapshot(&output);
  assert_eq!(measured.run(&mut output), Ok(()));
  assert_eq!(changed.get(), Some(([0; 3], *b"ab\0")));
  assert_eq!(samples.get(), 3);
  assert_eq!(write(b"abc").run(&mut output), Ok(()));
  let Ok(end) = bytes.snapshot(&output);
  assert_eq!(bytes.compare(start, end), Ok(([0; 3], *b"abc")));
}

#[test]
fn a_failed_operation_reports_its_partial_work_and_keeps_its_error() {
  let Ok(budget) = WorkerBudget::new(
    |used: &u32| Ok(*used),
    |before, after| Ok(after.checked_sub(before)),
  );
  let observed = Cell::new(None);
  let failing = |used: &mut u32| {
    *used = used.within_limits_add(4);
    Err::<(), _>(Full)
  };
  let measured = budget.measure(failing, |change| {
    observed.set(change);
    Ok(())
  });
  assert_eq!(measured.run(&mut 8), Err(Full));
  assert_eq!(observed.get(), Some(4));
  assert_eq!(budget.compare(8, 3), Ok(None));
}

#[test]
fn hosted_runs_take_fresh_readings_and_report_interrupted_work()
-> Result<(), console_core_effect_hosted::async_effect::DriveError> {
  use console_core_effect_hosted::{Cause, Effect, Exit, Runtime};
  use std::sync::atomic::{AtomicU32, Ordering};
  use std::sync::mpsc;

  let Ok(budget) = WorkerBudget::new(
    |count: &AtomicU32| Ok(count.load(Ordering::SeqCst)),
    |before, after| Ok(after.checked_sub(before)),
  );
  let (send, reports) = mpsc::sync_channel(3);
  let work = Effect::<u32, Full, AtomicU32>::from_sync(|count| {
    let before = count.swap(10, Ordering::SeqCst);
    Ok(before)
  });
  let measured = work.with_budget(budget, move |delta| {
    assert_eq!(send.try_send(delta), Ok(()));
    Ok(())
  });
  let runtime = Runtime::default();
  assert!(matches!(
    runtime.run(measured.clone(), AtomicU32::new(2)),
    Exit::Success(2)
  ));
  assert!(matches!(
    runtime.run(measured, AtomicU32::new(5)),
    Exit::Success(5)
  ));
  assert_eq!(reports.try_recv(), Ok(Some(8)));
  assert_eq!(reports.try_recv(), Ok(Some(5)));

  let (notify, interrupted) = mpsc::sync_channel(1);
  let waiting = Effect::<(), Full, AtomicU32>::from_async(|count| async move {
    count.store(7, Ordering::SeqCst);
    core::future::pending().await
  });
  let pending = waiting.with_budget(budget, move |delta| {
    assert_eq!(notify.try_send(delta), Ok(()));
    Ok(())
  });
  let Ok(mut driver) = runtime.test_driver(pending, AtomicU32::new(3), 20);
  driver.run_until_idle()?;
  assert!(matches!(
    interrupted.try_recv(),
    Err(mpsc::TryRecvError::Empty)
  ));
  driver.interrupt()?;
  assert!(matches!(
    driver.exit(),
    Ok(Some(Exit::Failure(Cause::Interrupt)))
  ));
  assert_eq!(interrupted.try_recv(), Ok(Some(4)));
  Ok(())
}
