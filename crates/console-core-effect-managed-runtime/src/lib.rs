//! Keep one acquired layer alive across a scoped session of hosted programs.

#![forbid(unsafe_code)]

use console_core_effect_runtime::{AsyncLayer, Effect, Exit, Runtime, ScopedDriver};
use core::future::Future;
use core::pin::Pin;

pub struct ManagedRuntime<S, E, R = ()> {
  pub runtime: Runtime,
  pub layer: AsyncLayer<S, E, R>,
}

impl<S: Send + Sync + 'static, E: Send + 'static, R: Send + Sync + 'static>
  ManagedRuntime<S, E, R>
{
  #[doc = "The borrowed driver can run multiple programs. Leaving the session"]
  #[doc = "drains its children before the shared service is released."]
  #[must_use]
  pub fn session<A: Send + 'static>(
    &self,
    provider: R,
    body: impl for<'a> Fn(
      &'a ScopedDriver<E, S>,
    ) -> Pin<Box<dyn Future<Output = Exit<A, E>> + Send + 'a>>
    + Send
    + Sync
    + 'static,
  ) -> Exit<A, E> {
    let work = Effect::with_scoped_driver(body);
    self.runtime.run(self.layer.clone().provide(work), provider)
  }
}
