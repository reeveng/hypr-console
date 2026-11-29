//! Runtime time and cooperative suspension for Rust async bodies.

use core::future::Future;
use core::time::Duration;
use std::boxed::Box;
use std::sync::Arc;

use crate::{Exit, LiveClock};

use super::{Effect, Runtime, clock, interruptible, yield_once};

#[doc = "The clock of the current effect run, shared with its fibers and schedules."]
#[derive(Clone)]
pub struct AsyncClock(clock::Clock);

impl AsyncClock {
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the clock supplies the current elapsed duration directly to async work"
    )
  )]
  pub fn elapsed(&self) -> Duration {
    let Ok(elapsed) = self.0.elapsed();

    elapsed
  }

  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the future completes only when the supplied deadline is reached. Its surrounding effect reports cancellation"
    )
  )]
  pub async fn sleep_until(&self, deadline: Duration) {
    let Ok(sleep) = self.0.clone().sleep_until(deadline);
    sleep.await;
  }
}

#[doc = "Suspend once so sibling fibers and interruption can be observed during continuously ready I/O."]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the effect driver resumes this cooperative suspension when it can poll again"
  )
)]
pub async fn yield_now() {
  let Ok(()) = yield_once().await;
}

impl Runtime {
  #[doc = "Share a live clock's elapsed-time origin with the host service."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "selecting a live clock is setup; Runtime::start reports startup failure"
    )
  )]
  pub fn with_live_clock(clock: LiveClock) -> Self {
    let Ok(configured) = clock::Clock::with_live(clock);

    Self(configured)
  }
}

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Run interruptible async work with access to this run's clock."]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "the recipe reports its typed exit once the driver runs it"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "the immutable factory and inputs survive for the duration of each scheduled execution"
    )
  )]
  pub fn timed<F>(make: impl Fn(Arc<R>, AsyncClock) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    let factory = Arc::new(make);
    Self::recipe(move |context| {
      let call = Arc::clone(&factory);
      let clock = AsyncClock(context.clock);

      interruptible(
        context.cancel,
        Box::pin(async move { call(context.services, clock).await }),
      )
    })
  }
}
