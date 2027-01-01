//! Annotations and thresholds follow one branch, including its child tasks.
use crate::{Cause, Exit, Runtime, TraceContext};
use console_core_effect_budget::WorkerBudget;
use console_core_effect_metric::{Outcome, Sample};
use console_core_effect_platform_logger::{Annotation, Message, Settings, Severity, log};
use console_core_never::Never;
use console_core_time::DurationArithmetic;

impl Runtime {
  pub fn with_logging(mut self, settings: Settings) -> Result<Self, Never> {
    self.1.logging = settings;
    Ok(self)
  }
}

impl TraceContext {
  fn record(&self, severity: Severity, Message { module, text }: Message) -> Result<(), Never> {
    use console_core_state_machine::portable::Effect;

    let mut settings = self.logging;

    match self.parent {
      Some(id) => log(
        severity,
        module,
        format_args!("{} span={}{}", text, id.0, self.annotations),
      )
      .run(&mut settings),
      None => log(
        severity,
        module,
        format_args!("{}{}", text, self.annotations),
      )
      .run(&mut settings),
    }
  }
}

impl<E: Send + 'static, R: Send + Sync + 'static> crate::Effect<(), E, R> {
  pub fn log(severity: Severity, message: Message) -> Self {
    Self::instrumented(move |_, _, trace| async move {
      let Ok(()) = trace.record(severity, message);
      Exit::Success(())
    })
  }
}

impl<A: Send + 'static, E: Send + 'static, R: Send + Sync + 'static> crate::Effect<A, E, R> {
  pub fn annotate(self, annotation: Annotation) -> Self {
    Self::recipe(move |mut context| {
      let Ok(()) = context.trace.annotations.insert(annotation);
      self.run(context)
    })
  }

  pub fn with_log_level(self, minimum: Severity) -> Self {
    Self::recipe(move |mut context| {
      context.trace.logging.minimum = minimum;
      self.run(context)
    })
  }

  #[doc = "Log only the supplied public label. Never format the failure payload."]
  pub fn log_failures(self, message: Message) -> Self {
    Self::recipe(move |context| {
      let trace = context.trace.clone();
      let task = self.run(context);
      async move {
        let exit = task.await;

        match &exit {
          Exit::Failure(Cause::Fail(_) | Cause::Die(_) | Cause::Sequential(..)) => {
            let Ok(()) = trace.record(Severity::Error, message);
          }
          Exit::Success(_) | Exit::Failure(Cause::Interrupt) => {}
        }

        exit
      }
    })
  }

  #[doc = "Sample this invocation's services before and after the wrapped work,"]
  #[doc = "including failure and interruption. Keep callbacks prompt and infallible."]
  #[doc = "Put the wrapper outside a retry to measure the whole sequence."]
  pub fn with_budget<Read, Compare, Snapshot, Report>(
    self,
    budget: WorkerBudget<Read, Compare>,
    report: impl Fn(Report) -> Result<(), Never> + Send + Sync + 'static,
  ) -> Self
  where
    Read: Fn(&R) -> Result<Snapshot, Never> + Send + Sync + 'static,
    Compare: Fn(Snapshot, Snapshot) -> Result<Report, Never> + Send + Sync + 'static,
    Snapshot: Send + 'static,
  {
    Self::recipe_with((budget, report), move |context, observer| {
      let work = context.clone();
      let services = context.services;
      let Ok(before) = observer.0.snapshot(services.as_ref());
      let task = self.run(work);
      async move {
        let (reader, record) = observer.as_ref();
        let result = task.await;
        let Ok(after) = reader.snapshot(services.as_ref());
        let Ok(change) = reader.compare(before, after);
        let Ok(()) = record(change);
        result
      }
    })
  }

  #[doc = "The supplied recorder must be nonblocking and must not panic."]
  pub fn measure(
    self,
    name: &'static str,
    observe: impl Fn(Sample) -> Result<(), Never> + Send + Sync + 'static,
  ) -> Self {
    Self::recipe_with(observe, move |context, record| {
      let clock = context.clock.clone();
      let span = context.trace.parent.map(|id| id.0);
      let Ok(start) = clock.elapsed();
      let task = self.run(context);
      async move {
        let exit = task.await;
        let Ok(finish) = clock.elapsed();
        let outcome = match &exit {
          Exit::Success(_) => Outcome::Success,
          Exit::Failure(Cause::Fail(_)) => Outcome::Failure,
          Exit::Failure(Cause::Die(_)) => Outcome::Defect,
          Exit::Failure(Cause::Interrupt) => Outcome::Interrupted,
          Exit::Failure(Cause::Sequential(..)) => Outcome::Combined,
        };
        let Ok(()) = record(Sample {
          name,
          span,
          outcome,
          duration: finish.within_limits_subtract(start),
        });
        exit
      }
    })
  }
}
