use std::io;

use console_core_effect::{Cause, Context, Exit, Layer};
use console_events::ipc::{self, Watch};

use super::{Cannot, surfaces};

#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "the layer returns the bar's exit including cleanup failures from either worker"
  )
)]
pub(super) fn scoped<Requirements>(
  requirements: &mut Requirements,
  open: impl FnOnce(&mut Requirements) -> Result<Option<Watch>, ipc::Error>,
  start: impl FnOnce(&mut Requirements, &Context<&Option<Watch>>) -> io::Result<surfaces::Direct>,
  run: impl FnOnce(
    &mut Requirements,
    Context<(&Option<Watch>, &mut surfaces::Worker)>,
  ) -> Result<(), Cannot>,
) -> Exit<(), Cannot> {
  let Ok(layer) = Layer::scoped(
    |input: &mut Requirements| {
      let workspace = match open(input) {
        Ok(watch) => watch,
        Err(fault) => {
          console_core_logging::debug!("console-bar: workspace feed unavailable: {fault}");

          None
        }
      };

      Ok(workspace)
    },
    close,
  );

  let Ok(compositor) = Layer::scoped(
    |(input, context): &mut (&mut Requirements, Context<&Option<Watch>>)| {
      start(input, context).map_err(Cannot::Pipe)
    },
    |worker: surfaces::Direct, _exit: &Exit<(), Cannot>| {
      worker.close().map_err(Cannot::CompositorWorker)
    },
  );
  let Ok(merged) = layer.provide_merge(compositor);

  merged.provide(requirements, |input, context| {
    let Ok((workspace, direct)) = context.into_services();
    let Ok(worker) = direct.worker();
    let Ok(upstream) = Context::borrowed(workspace);
    let Ok(services) = upstream.with(worker);

    match run(input, services) {
      Ok(()) => Exit::Success(()),
      Err(fault) => Exit::Failure(Cause::Fail(fault)),
    }
  })
}

fn close(watch: Option<Watch>, _exit: &Exit<(), Cannot>) -> Result<(), Cannot> {
  let feed = match watch {
    Some(feed) => feed,
    None => return Ok(()),
  };

  match feed.close() {
    Exit::Success(()) | Exit::Failure(Cause::Interrupt) => Ok(()),
    Exit::Failure(cause) => Err(Cannot::WorkspaceFeed(cause)),
  }
}
