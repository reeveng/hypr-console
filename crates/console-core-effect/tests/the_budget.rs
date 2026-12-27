use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect::budget::{Failure, Metered, call, copying};
use console_core_effect::portable::{Effect, try_fold};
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
