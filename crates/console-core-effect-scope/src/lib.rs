//! Scope a handle borrowed from a portable provider.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

#[doc = "Synchronous handle scopes preserve both failures without boxing them."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeError<E, BodyError = E> {
  Acquire(E),
  Use(BodyError),
  Release(E),
  UseAndRelease(BodyError, E),
}

#[doc = "Borrow the same provider to open, use and retire a handle. The body"]
#[doc = "runs once after a successful open. Both returned outcomes trigger release."]
#[must_use = "this effect does nothing until it is run"]
pub fn using<Handle: Copy, Value, Error, BodyError, Provider: ?Sized, Work, Cleanup>(
  acquire: impl Effect<Handle, Error, Provider>,
  body: impl FnOnce(Handle) -> Work,
  release: impl FnOnce(Handle) -> Cleanup,
) -> impl Effect<Value, ScopeError<Error, BodyError>, Provider>
where
  Work: Effect<Value, BodyError, Provider>,
  Cleanup: Effect<(), Error, Provider>,
{
  move |provider: &mut Provider| {
    let Ok(result) = console_core_state_machine::scope::run(
      provider,
      |owner| {
        acquire
          .run(owner)
          .map_err(|error| Err(ScopeError::Acquire(error)))
      },
      |owner, handle| body(*handle).run(owner),
      |owner, handle, outcome| match (outcome, release(handle).run(owner)) {
        (result, Ok(())) => result.map_err(ScopeError::Use),
        (Err(error), Err(cleanup)) => Err(ScopeError::UseAndRelease(error, cleanup)),
        (Ok(_), Err(error)) => Err(ScopeError::Release(error)),
      },
    );

    result
  }
}
