//! Runtime time and cooperative suspension for Rust async bodies.

use console_core_never::Never;
use console_core_time::Duration;
use core::future::Future;
use std::boxed::Box;
use std::sync::Arc;

use crate::{Exit, LiveClock};

use super::{Effect, Runtime, interruptible, yield_once};

#[doc = "The clock of the current effect run, shared with its fibers and schedules."]
#[derive(Clone)]
pub struct AsyncClock(pub(super) console_core_effect_clock::Clock);

impl AsyncClock {
  pub fn elapsed(&self) -> Result<Duration, Never> {
    self.0.elapsed()
  }

  pub async fn sleep_until(&self, deadline: Duration) -> Result<(), Never> {
    let Ok(sleep) = self.0.clone().sleep_until(deadline);
    sleep.await;
    Ok(())
  }
}

#[doc = "Suspend once so sibling fibers and interruption can be observed during continuously ready I/O."]
pub async fn yield_now() -> Result<(), Never> {
  yield_once().await
}

impl From<LiveClock> for Runtime {
  #[doc = "Share a live clock's elapsed-time origin with the host service."]
  fn from(clock: LiveClock) -> Self {
    let Ok(configured) = console_core_effect_clock::Clock::with_live(clock);

    Self(configured, super::TraceContext::default())
  }
}

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Run interruptible async work with access to this run's clock."]
  pub fn timed<F>(make: impl Fn(Arc<R>, AsyncClock) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    Self::instrumented(move |services, clock, _trace| make(services, clock))
  }

  #[doc = "Supply the current span as well as the runtime clock to a future."]
  pub fn instrumented<F>(
    make: impl Fn(Arc<R>, AsyncClock, super::TraceContext) -> F + Send + Sync + 'static,
  ) -> Self
  where
    F: Future<Output = Exit<A, E>> + Send + 'static,
  {
    Self::recipe_with(make, move |context, call| {
      let clock = AsyncClock(context.clock);

      interruptible(
        context.cancel,
        Box::pin(async move { call(context.services, clock, context.trace).await }),
      )
    })
  }
}
