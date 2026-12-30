//! Span ancestry belongs to a branch. Siblings share the recorder and ID sequence.
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use console_core_never::Never;
use console_core_time::Duration;
use console_core_tracing::{Descriptor, Observation, Span, SpanId, Timeline};

use super::{AsyncClock, Effect, Runtime};

impl Timeline for AsyncClock {
  fn timestamp(&self) -> Result<Duration, Never> {
    self.elapsed()
  }
}

struct Recorder {
  next: AtomicU64,
  record: std::boxed::Box<dyn Fn(Observation) + Send + Sync>,
}

#[derive(Clone, Default)]
pub struct TraceContext {
  pub(super) logging: console_core_effect_platform_logger::Settings,
  pub(super) annotations: console_core_effect_platform_logger::Annotations,
  recorder: Option<Arc<Recorder>>,
  pub(super) parent: Option<SpanId>,
}

impl Runtime {
  #[doc = "Install a nonblocking observer shared by all runs of this runtime."]
  pub fn with_recorder(
    mut self,
    record: impl Fn(Observation) + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    self.1.recorder = Some(Arc::new(Recorder {
      next: AtomicU64::new(1),
      record: std::boxed::Box::new(record),
    }));
    Ok(self)
  }
}

impl Recorder {
  fn start<'a>(
    &'a self,
    clock: &'a AsyncClock,
    name: &'static str,
    parent: Option<SpanId>,
  ) -> Result<Option<Span<'a, AsyncClock, impl Fn(Observation) + 'a>>, Never> {
    let id = match self
      .next
      .try_update(Ordering::SeqCst, Ordering::SeqCst, |id| id.checked_add(1))
    {
      Ok(id) => SpanId(id),
      Err(_exhausted) => return Ok(None),
    };
    let description = Descriptor { id, name, parent };
    Span::started(clock, |event| (self.record)(event), description).map(Some)
  }
}

impl TraceContext {
  #[doc = "Measure a borrowed operation inside the current effect."]
  pub fn span<'a>(
    &'a self,
    clock: &'a AsyncClock,
    name: &'static str,
  ) -> Result<Option<Span<'a, AsyncClock, impl Fn(Observation) + 'a>>, Never> {
    match &self.recorder {
      Some(recorder) => recorder.start(clock, name, self.parent),
      None => Ok(None),
    }
  }
}

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Instrument each invocation without introducing a resource scope."]
  pub fn with_span(self, name: &'static str) -> Self {
    let work = self;
    Self::boxed_recipe(move |mut context| {
      let recorder = match &context.trace.recorder {
        None => return work.run(context),
        Some(recorder) => Arc::clone(recorder),
      };
      let effect = work.clone();
      std::boxed::Box::pin(async move {
        let clock = AsyncClock(context.clock.clone());
        let Ok(span) = recorder.start(&clock, name, context.trace.parent);

        match span.as_ref() {
          Some(active) => {
            let Ok(id) = active.id();
            context.trace.parent = Some(id);
          }
          None => {}
        }

        effect.run(context).await
      })
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_tracing::Phase;

  const LAST: u64 = u64::MAX - 1;

  #[test]
  fn exhaustion_never_reuses_a_span_id_or_emits_an_unpaired_event() {
    let (send, received) = std::sync::mpsc::sync_channel(2);
    let recorder = Recorder {
      next: AtomicU64::new(LAST),
      record: Box::new(move |event| assert_eq!(send.try_send(event), Ok(()))),
    };
    let clock = AsyncClock(console_core_effect_clock::Clock::Test(Default::default()));
    let Ok(last) = recorder.start(&clock, "last", None);
    drop(last);
    let Ok(exhausted) = recorder.start(&clock, "exhausted", None);
    assert!(exhausted.is_none());
    let events = received
      .try_iter()
      .map(|event| (event.span.id, event.phase));
    assert!(events.eq([
      (SpanId(LAST), Phase::Started),
      (
        SpanId(LAST),
        Phase::Finished {
          duration: Duration::ZERO
        }
      ),
    ]));
  }
}
