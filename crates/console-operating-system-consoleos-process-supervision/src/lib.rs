//! Run one process to completion, including cleanup on admission and execution errors.

#![no_std]
#![forbid(unsafe_code)]

pub mod pipe;

use console_core_state_machine::identity::{Context, Program};
use console_kernel::files::Digest;
use console_kernel::programs::{Exit, Fault, Lifetime, Session};
use console_kernel::software::StorePath;

pub fn execute<D: Digest + Clone, Value, Failure>(
  session: &mut Session<D>,
  program: Program,
  path: &StorePath,
  run: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
) -> Result<Result<Value, Failure>, Fault> {
  let started = session.launch(program, Lifetime::Supervised)?;
  let context = started.context;
  let result = session
    .executable(context, path)
    .and_then(|()| session.read_object(context, path))
    .map(|code| run(context, code));
  settle(session, context, &result)?;
  result
}

fn settle<D: Digest + Clone, Value, Failure>(
  session: &mut Session<D>,
  context: Context,
  result: &Result<Result<Value, Failure>, Fault>,
) -> Result<(), Fault> {
  let exit = match result {
    Ok(Ok(_)) => Exit::Completed,
    Ok(Err(_execution)) => Exit::Failed,
    Err(_admission) => Exit::Failed,
  };
  session.end(context, exit)?;
  session.join(context).map(|_settled| ())
}
