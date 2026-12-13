//! A scoped retry exercised by the UEFI boot test.

use console_core_time::Duration;
use core::cell::Cell;
use core::fmt;
use core::ops::ControlFlow;

use console_core_effect::{Cause, Exit, Layer, Schedule};

const DELAY: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
  Busy,
  Available,
  Finished,
}

pub(crate) struct UnexpectedRetry;

impl fmt::Display for UnexpectedRetry {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    to.write_str("expected one retry and two scope releases")
  }
}

pub(crate) fn run() -> Result<(), UnexpectedRetry> {
  let attempt = Cell::new(Attempt::Busy);
  let elapsed = Cell::new(Duration::ZERO);
  let released = Cell::new(0_u8);
  let Ok(spaced) = Schedule::spaced(DELAY);
  let Ok(schedule) = spaced.up_to(DELAY.saturating_mul(2));
  let result = console_core_effect::retry_scheduled(
    schedule,
    &mut (),
    |unit| {
      let ended = once(unit, &attempt, &released);

      match ended {
        Exit::Success(()) => ControlFlow::Break(Ok(())),
        Exit::Failure(Cause::Fail(Attempt::Busy)) => ControlFlow::Continue(Attempt::Busy),
        Exit::Failure(_) => ControlFlow::Break(Err(Attempt::Finished)),
      }
    },
    || Ok(elapsed.get()),
    |(), delay| {
      elapsed.set(elapsed.get().saturating_add(delay));

      ControlFlow::Continue(())
    },
  );

  match (result, elapsed.get(), released.get()) {
    (Ok(()), DELAY, 2) => Ok(()),
    _ => Err(UnexpectedRetry),
  }
}

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the attempt returns the layer's typed exit"
  )
)]
fn once(unit: &mut (), attempt: &Cell<Attempt>, released: &Cell<u8>) -> Exit<(), Attempt> {
  let Ok(layer) = Layer::scoped(
    |_: &mut ()| Ok(attempt.replace(Attempt::Available)),
    |_, _: &Exit<(), Attempt>| {
      released.set(released.get().saturating_add(1));

      Ok(())
    },
  );

  layer.provide(unit, |_, service| {
    let Ok(outcome) = service.service();

    match outcome {
      Attempt::Busy => Exit::Failure(Cause::Fail(Attempt::Busy)),
      Attempt::Available => Exit::Success(()),
      Attempt::Finished => Exit::Failure(Cause::Fail(Attempt::Finished)),
    }
  })
}
