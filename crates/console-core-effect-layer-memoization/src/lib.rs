//! Share one scoped acquisition within a graph. No registry lives across runs.
//! Build the upstream service once before any branches and pass the same
//! instance to each dependent, including concurrent consumers. Build a
//! separate graph for another authority or a fresh acquisition.
#![forbid(unsafe_code)]

use console_core_effect_runtime::{AsyncLayer, Effect};
use console_core_never::Never;
use core::future::ready;

pub fn graph<S, T, E, R>(
  source: AsyncLayer<S, E, R>,
  dependents: impl FnOnce(AsyncLayer<S, E, S>) -> AsyncLayer<T, E, S>,
) -> Result<AsyncLayer<T, E, R>, Never>
where
  S: Send + Sync + 'static,
  T: Send + Sync + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  let reuse = AsyncLayer::new(Effect::from_async(|service| ready(Ok(service))));
  Ok(source.then(dependents(reuse)))
}
