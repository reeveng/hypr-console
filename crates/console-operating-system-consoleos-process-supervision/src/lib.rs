//! Run one process to completion, including cleanup on admission and execution errors.

#![no_std]
#![forbid(unsafe_code)]

pub mod pipe;

use console_core_state_machine::{
  identity::{Context, Program},
  portable::Effect,
  scope,
};
use console_operating_system_consoleos_file_versions::Digest;
use console_operating_system_consoleos_programs::{Execution, Exit, Fault, Lifetime, Session};
use console_operating_system_consoleos_software::StorePath;

pub fn execute<D: Digest + Clone, Value, Failure>(
  session: &mut Session<D, Execution>,
  program: Program,
  path: &StorePath,
  run: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
) -> Result<Result<Value, Failure>, Fault> {
  supervise(program, path, run).run(session)
}

#[doc = "A dropped, unstarted invocation owns no context. Once launched, both"]
#[doc = "authorization and dispatch return through the same end and join path."]
#[doc = "A cleanup fault takes precedence over the invocation's result."]
#[must_use = "run this effect against the session to launch the program"]
pub fn supervise<D: Digest + Clone, Value, Failure>(
  program: Program,
  path: &StorePath,
  run: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
) -> impl Effect<Result<Value, Failure>, Fault, Session<D, Execution>> {
  move |session: &mut Session<D, Execution>| {
    let Ok(outcome) = scope::run(
      session,
      |owner| {
        owner
          .launch(program, Lifetime::Supervised)
          .map(|started| started.context)
          .map_err(Err)
      },
      |owner, context| {
        owner.executable(*context, path)?;
        let code = owner.read_object(*context, path)?;
        Ok(run(*context, code))
      },
      |owner, context, result| {
        settle(owner, context, &result)?;
        result
      },
    );
    outcome
  }
}

fn settle<D: Digest + Clone, Value, Failure>(
  session: &mut Session<D, Execution>,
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
