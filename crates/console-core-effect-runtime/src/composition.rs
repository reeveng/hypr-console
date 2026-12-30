//! Lazy constructors, typed recovery, and scoped composition for hosted effects.

use core::future::{Future, ready};
use std::boxed::Box;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::{
  Cancel, ContextOf, Effect, Interrupted, Task, combine, combine_failure, discard, from_result,
  guarded, scoped,
};
use crate::{Cause, Defect, Exit, portable};

impl<A, E, R> Effect<A, E, R>
where
  A: Send + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  #[doc = "Pass this recipe to a function that composes it with other effects."]
  #[must_use = "run the resulting recipe"]
  pub fn pipe<B, Failure, Services>(
    self,
    apply: impl FnOnce(Self) -> Effect<B, Failure, Services>,
  ) -> Effect<B, Failure, Services> {
    apply(self)
  }

  #[doc = "Lift an already available value into a reusable effect."]
  pub fn succeed(value: A) -> Self
  where
    A: Clone + Sync,
  {
    Self::from_sync(move |_| Ok(value.clone()))
  }

  #[doc = "Construct a typed failure separately for each run."]
  pub fn fail(make: impl Fn() -> E + Send + Sync + 'static) -> Self {
    Self::from_sync(move |_| Err(make()))
  }

  #[doc = "Run a synchronous callback with the provided services. The callback runs"]
  #[doc = "on the effect driver and must return promptly to allow siblings to run."]
  pub fn from_sync(run: impl Fn(&R) -> Result<A, E> + Send + Sync + 'static) -> Self {
    Self::from_async(move |services| ready(run(&services)))
  }

  #[doc = "Obtain a fresh portable recipe per run and give it a borrow of the hosted"]
  #[doc = "services. The portable operation runs synchronously on the effect driver."]
  pub fn from_portable<P>(make: impl Fn() -> P + Send + Sync + 'static) -> Self
  where
    P: for<'service> portable::Effect<A, E, &'service R>,
  {
    Self::from_sync(move |services| portable::run_shared(make(), services))
  }

  #[doc = "Decide which recipe to run at execution time using the same scope."]
  pub fn suspend(make: impl Fn() -> Self + Send + Sync + 'static) -> Self {
    Self::recipe_with(make, move |context, start| async move {
      match context.cancel.check() {
        Ok(()) => start().run(context).await,
        Err(Interrupted) => Exit::Failure(Cause::Interrupt),
      }
    })
  }

  #[doc = "Run a dependent effect on success and keep the original value."]
  pub fn tap<B>(self, inspect: impl Fn(&A) -> Effect<B, E, R> + Send + Sync + 'static) -> Self
  where
    B: Send + 'static,
  {
    Self::recipe_with(inspect, move |context, observe| {
      let work = self.run(context.clone());
      async move {
        match work.await {
          Exit::Success(value) => {
            let inspected = observe(&value).run(context).await;

            match inspected {
              Exit::Success(_) => Exit::Success(value),
              Exit::Failure(cause) => combine_failure(cause, discard(value)),
            }
          }
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  #[doc = "Run two effects in order, preserving both values and their shared scope."]
  pub fn zip<B: Send + 'static>(self, other: Effect<B, E, R>) -> Effect<(A, B), E, R> {
    Effect::recipe(move |context| {
      let left = self.run(context.clone());
      let right = other.clone();
      async move {
        match left.await {
          Exit::Success(first) => match right.run(context).await {
            Exit::Success(second) => Exit::Success((first, second)),
            Exit::Failure(cause) => combine_failure(cause, discard(first)),
          },
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  #[doc = "Run the attempt in a child scope and recover a plain typed failure after it closes."]
  pub fn catch_error(self, recover: impl Fn(E) -> Self + Send + Sync + 'static) -> Self {
    Self::recipe_with(recover, move |context, fallback| {
      let attempt = scoped(self.clone(), context.clone());
      async move {
        match attempt.await {
          Exit::Failure(Cause::Fail(error)) => match context.cancel.check() {
            Ok(()) => fallback(error).run(context).await,
            Err(Interrupted) => Exit::Failure(Cause::Interrupt),
          },
          finished @ (Exit::Success(_)
          | Exit::Failure(
            Cause::Interrupt | Cause::Die(_) | Cause::Sequential(_, _),
          )) => finished,
        }
      }
    })
  }

  #[doc = "Translate every typed failure, including failures from child cleanup."]
  #[doc = "The inner scope closes before its exit crosses the error-type boundary."]
  pub fn map_error<F>(self, map: impl Fn(E) -> F + Send + Sync + 'static) -> Effect<A, F, R>
  where
    F: Send + 'static,
  {
    Effect::<A, F, R>::recipe_with(map, move |context, translate| {
      let work = scoped(self.clone(), context);
      async move {
        match work.await {
          Exit::Success(value) => Exit::Success(value),
          Exit::Failure(cause) => {
            let Ok(mapped) = cause.map_error(&*translate);
            Exit::Failure(mapped)
          }
        }
      }
    })
  }

  #[doc = "Observe the completed scope's exit as a value. Interruption requested by"]
  #[doc = "the enclosing driver still propagates, preserving any failure already reported by the scope."]
  pub fn exit(self) -> Effect<Exit<A, E>, E, R> {
    Effect::recipe(move |context| {
      let work = scoped(self.clone(), context.clone());
      async move {
        let exit = work.await;

        match (context.cancel.check(), exit) {
          (Ok(()), finished) => Exit::Success(finished),
          (Err(Interrupted), Exit::Success(value)) => {
            combine_failure(Cause::Interrupt, discard(value))
          }
          (Err(Interrupted), Exit::Failure(cause)) => Exit::Failure(cause),
        }
      }
    })
  }

  #[doc = "Run a finalizer effect with the same services after this scope drains."]
  #[doc = "The finalizer completes even when the caller interrupts the work."]
  pub fn ensuring(self, finalizer: Effect<(), E, R>) -> Self {
    self.on_exit_effect(move |_| finalizer.clone())
  }

  #[doc = "Choose an effectful finalizer from the completed scope's exit."]
  #[doc = "The finalizer uses the same services and clock in its own scope."]
  pub fn on_exit_effect(
    self,
    finalize: impl Fn(&Exit<A, E>) -> Effect<(), E, R> + Send + Sync + 'static,
  ) -> Self {
    self.on_exit_task(move |exit, context| {
      scoped(
        finalize(exit),
        ContextOf {
          cancel: Cancel::default(),
          ..context
        },
      )
    })
  }

  #[doc = "Observe the exit after this effect's children and resources have finished."]
  #[doc = "The finalizer runs to completion even when the fiber is interrupted."]
  pub fn on_exit<F>(self, finish: impl Fn(&Exit<A, E>) -> F + Send + Sync + 'static) -> Self
  where
    F: Future<Output = Result<(), E>> + Send + 'static,
  {
    self.on_exit_task(move |exit, _| {
      let cleanup = finish(exit);
      guarded(Box::pin(async move { from_result(cleanup.await) }), None)
    })
  }

  fn on_exit_task(
    self,
    finalize: impl Fn(&Exit<A, E>, ContextOf<E, R>) -> Task<(), E> + Send + Sync + 'static,
  ) -> Self {
    Self::recipe_with(finalize, move |context, cleanup_for| {
      let work = scoped(self.clone(), context.clone());
      async move {
        let exit = work.await;
        let cleanup = match catch_unwind(AssertUnwindSafe(|| cleanup_for(&exit, context))) {
          Ok(release) => release.await,
          Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
        };

        combine(exit, cleanup)
      }
    })
  }

  #[doc = "Defer the start using the runtime clock."]
  pub fn delay(self, duration: console_core_time::Duration) -> Self {
    Effect::sleep(duration).and_then(move |()| self.clone())
  }
}
