//! Typed async service acquisition. Composed layers share one acquisition scope.

use core::future::Future;
use std::sync::Arc;

use super::Effect;
use crate::Exit;

#[doc = r#"
`AsyncLayer<S, E, R>` builds `S` from `R` or fails with `E`. Use `value` for
an existing service, `effect` for a fresh one and `scoped` for resources
whose release must wait for the scope to drain. Share an acquisition by
putting it before a `zip`. Running two copies of a constructor acquires twice.

```
use console_core_effect::{AsyncLayer, Effect, Exit, Runtime};

struct Device(u32);
let device = AsyncLayer::effect(Effect::from_sync(|port: &u32| Ok(Device(*port))));
let read = Effect::<u32, (), Device>::from_sync(|device| Ok(device.0));
let program = AsyncLayer::value(7).then(device).provide(read);
assert!(matches!(Runtime::default().run(program, ()), Exit::Success(7)));
```
"#]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "the scope releases the service once after all of its child futures stop borrowing it"
  )
)]
pub struct AsyncLayer<S, E, R = ()>(Effect<Arc<S>, E, R>);

impl<S, E, R> Clone for AsyncLayer<S, E, R> {
  fn clone(&self) -> Self {
    Self(self.0.clone())
  }
}

#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "layer construction is lazy and acquisition failures are reported through the effect exit"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "composed layers reuse one acquired service while the owning scope controls cleanup"
  )
)]
impl<S, E, R> AsyncLayer<S, E, R>
where
  S: Send + Sync + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  pub fn new(acquire: Effect<Arc<S>, E, R>) -> Self {
    Self(acquire)
  }

  #[doc = "Construct a fresh service on each run from the required environment."]
  pub fn effect(acquire: Effect<S, E, R>) -> Self {
    Self::new(acquire.map(Arc::new))
  }

  #[doc = "Release the service once after the program and its children finish."]
  pub fn scoped<F>(
    acquire: Effect<S, E, R>,
    release: impl Fn(Arc<S>) -> F + Send + Sync + 'static,
  ) -> Self
  where
    F: Future<Output = Result<(), E>> + Send + 'static,
  {
    Self::new(Effect::acquire_release(acquire, release))
  }

  #[doc = "Share an existing value across runs of this recipe."]
  pub fn value(service: S) -> Self {
    let shared = Arc::new(service);
    Self::new(Effect::from_async(move |_| {
      let leased = Arc::clone(&shared);
      async move { Ok(leased) }
    }))
  }

  #[doc = "Acquire the layer, run the program, and close their shared scope."]
  pub fn provide<A>(self, program: Effect<A, E, S>) -> Effect<A, E, R>
  where
    A: Send + 'static,
  {
    self.supply(program).scoped()
  }

  #[doc = "Keep one open scope across the graph. Closing it between constructors"]
  #[doc = "would release the upstream service before the program could use it."]
  fn supply<A: Send + 'static>(self, program: Effect<A, E, S>) -> Effect<A, E, R> {
    Effect::recipe(move |context| {
      let acquisition = self.0.run(context.clone());
      let body = program.clone();
      async move {
        match acquisition.await {
          Exit::Success(service) => {
            let Ok(provided) = context.with_services(service);
            body.run(provided).await
          }
          Exit::Failure(cause) => Exit::Failure(cause),
        }
      }
    })
  }

  #[doc = "Supply this layer to a dependent constructor, hiding the upstream service."]
  pub fn then<T>(self, next: AsyncLayer<T, E, S>) -> AsyncLayer<T, E, R>
  where
    T: Send + Sync + 'static,
  {
    AsyncLayer::new(self.supply(next.0))
  }

  #[doc = "Build two services in order against the same input service."]
  pub fn zip<T>(self, other: AsyncLayer<T, E, R>) -> AsyncLayer<(Arc<S>, Arc<T>), E, R>
  where
    T: Send + Sync + 'static,
  {
    AsyncLayer::effect(self.0.zip(other.0))
  }

  #[doc = "Acquire the dependency once and pass it to the dependent layer."]
  #[doc = "Use `zip` when several layers need the same dependency."]
  pub fn provide_merge<T>(self, other: AsyncLayer<T, E, S>) -> AsyncLayer<(Arc<S>, Arc<T>), E, R>
  where
    T: Send + Sync + 'static,
  {
    AsyncLayer::new(self.0.and_then(move |dependency| {
      let shared = Arc::clone(&dependency);
      other
        .0
        .clone()
        .requiring(move |_| Arc::clone(&shared))
        .map(move |provided| Arc::new((Arc::clone(&dependency), provided)))
    }))
  }
}
