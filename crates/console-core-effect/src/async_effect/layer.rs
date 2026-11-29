//! Typed async service acquisition. Composed layers share one acquisition scope.

use std::sync::Arc;

use super::Effect;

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
    self
      .0
      .and_then(move |service| program.clone().requiring(move |_| Arc::clone(&service)))
      .scoped()
  }

  #[doc = "Build two services in order against the same input service."]
  pub fn zip<T>(self, other: AsyncLayer<T, E, R>) -> AsyncLayer<(Arc<S>, Arc<T>), E, R>
  where
    T: Send + Sync + 'static,
  {
    AsyncLayer::new(self.0.and_then(move |first| {
      other
        .0
        .clone()
        .map(move |second| Arc::new((Arc::clone(&first), second)))
    }))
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
