//! A host runs or starts the resulting effect on its own Runtime.
//! Child cleanup precedes shutdown, which precedes release of the platform.
#![forbid(unsafe_code)]

use console_core_effect_platform_logger::Message;
use console_core_effect_runtime::{AsyncLayer, Effect};

pub fn program<A, S, E, R>(
  platform: AsyncLayer<S, E, R>,
  main: Effect<A, E, S>,
  shutdown: Effect<(), E, S>,
) -> Effect<A, E, R>
where
  A: Send + 'static,
  S: Send + Sync + 'static,
  E: Send + 'static,
  R: Send + Sync + 'static,
{
  let body = main
    .with_span("program.run")
    .ensuring(shutdown.with_span("program.shutdown"));
  platform
    .provide(body)
    .log_failures(Message {
      module: "platform_runtime",
      text: "program failed",
    })
    .with_span("platform.session")
}
