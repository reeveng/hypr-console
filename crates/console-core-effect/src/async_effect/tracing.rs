//! Span ancestry belongs to a branch. Siblings share the recorder and ID sequence.
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use console_core_never::Never;
use console_core_time::Duration;
use console_core_tracing::{Descriptor, Observation, Span, SpanId, Timeline};

use super::{AsyncClock, Effect, Runtime};

impl Timeline for AsyncClock {
  fn timestamp(&self) -> Result<Duration, Never> {
    Ok(self.elapsed())
  }
}

struct Recorder {
  next: AtomicU64,
  record: std::boxed::Box<dyn Fn(Observation) + Send + Sync>,
}

#[derive(Clone, Default)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "sibling fibers must publish to the same recorder and use one span ID sequence"
  )
)]
pub struct TraceContext {
  recorder: Option<Arc<Recorder>>,
  parent: Option<SpanId>,
}

impl Runtime {
  #[doc = "Install a nonblocking observer shared by all runs of this runtime."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "all root runs and child fibers inherit the same recorder"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "configuring a runtime only installs a callback and starts no work"
    )
  )]
  pub fn with_recorder(mut self, record: impl Fn(Observation) + Send + Sync + 'static) -> Self {
    self.1.recorder = Some(Arc::new(Recorder {
      next: AtomicU64::new(1),
      record: std::boxed::Box::new(record),
    }));
    self
  }
}

impl Recorder {
  fn start<'a>(
    &'a self,
    clock: &'a AsyncClock,
    name: &'static str,
    parent: Option<SpanId>,
  ) -> Result<Span<'a, AsyncClock, impl Fn(Observation) + 'a>, Never> {
    let description = Descriptor {
      id: SpanId(self.next.fetch_add(1, Ordering::SeqCst)),
      name,
      parent,
    };
    Span::started(clock, |event| (self.record)(event), description)
  }
}

impl TraceContext {
  #[doc = "Measure a borrowed operation inside the current effect."]
  pub fn span<'a>(
    &'a self,
    clock: &'a AsyncClock,
    name: &'static str,
  ) -> Result<Option<Span<'a, AsyncClock, impl Fn(Observation) + 'a>>, Never> {
    self
      .recorder
      .as_ref()
      .map(|recorder| recorder.start(clock, name, self.parent))
      .transpose()
  }
}

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Instrument each invocation without introducing a resource scope."]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "an effect factory is shared across retries and concurrent runs"
    )
  )]
  pub fn with_span(self, name: &'static str) -> Self {
    let work = self;
    Self(std::sync::Arc::new(move |mut context| {
      let recorder = match &context.trace.recorder {
        None => return work.run(context),
        Some(recorder) => Arc::clone(recorder),
      };
      let effect = work.clone();
      std::boxed::Box::pin(async move {
        let clock = AsyncClock(context.clock.clone());
        let Ok(span) = recorder.start(&clock, name, context.trace.parent);
        let Ok(id) = span.id();
        context.trace.parent = Some(id);
        effect.run(context).await
      })
    }))
  }
}
