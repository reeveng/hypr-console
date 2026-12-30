//! Acquire, use and release one resource in the same scope.

#![cfg_attr(not(any(feature = "host", test)), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use console_core_never::Never;
pub use console_program_lifetime_exit::{Cause, Defect, Exit};
#[cfg(feature = "host")]
use std::panic::{AssertUnwindSafe, catch_unwind};

pub struct Resource<Acquire, Release> {
  acquire: Acquire,
  release: Release,
}

pub fn acquire_release<Acquire, Release>(
  acquire: Acquire,
  release: Release,
) -> Result<Resource<Acquire, Release>, Never> {
  Ok(Resource { acquire, release })
}

impl<Acquire, Release> Resource<Acquire, Release> {
  #[doc = "Acquire and use a resource, then release it with the body's exit. A successful acquisition is released once on success, failure, and interruption. The host feature also captures unwinding panics and runs cleanup."]
  #[must_use]
  pub fn scoped<Context, R, A, E>(
    self,
    context: &mut Context,
    run: impl FnOnce(&mut Context, &mut R) -> Exit<A, E>,
  ) -> Exit<A, E>
  where
    Acquire: FnOnce(&mut Context) -> Result<R, E>,
    Release: FnOnce(R, &Exit<A, E>) -> Result<(), E>,
  {
    let Resource { acquire, release } = self;
    let Ok(scoped) = acquire_release(
      acquire,
      |_: &mut Context, resource: R, exit: &Exit<A, E>| release(resource, exit),
    );

    scoped.scoped_with_context(context, run)
  }

  #[doc = "Release the resource using the same supplied context used for acquisition and the body."]
  #[must_use]
  pub fn scoped_with_context<Context, R, A, E>(
    self,
    context: &mut Context,
    run: impl FnOnce(&mut Context, &mut R) -> Exit<A, E>,
  ) -> Exit<A, E>
  where
    Acquire: FnOnce(&mut Context) -> Result<R, E>,
    Release: FnOnce(&mut Context, R, &Exit<A, E>) -> Result<(), E>,
  {
    let Ok(result) = console_core_state_machine::scope::run(
      context,
      |input| match outcome(input, self.acquire) {
        Exit::Success(value) => Ok(value),
        Exit::Failure(cause) => Err(Exit::Failure(cause)),
      },
      |input, resource| match outcome((input, resource), |(owner, acquired)| {
        Ok::<_, E>(run(owner, acquired))
      }) {
        Exit::Success(exit) => exit,
        Exit::Failure(cause) => Exit::Failure(cause),
      },
      |input, resource, ended| release_after(self.release, input, resource, ended),
    );

    result
  }
}

fn release_after<Context, R, A, E>(
  release: impl FnOnce(&mut Context, R, &Exit<A, E>) -> Result<(), E>,
  context: &mut Context,
  resource: R,
  ended: Exit<A, E>,
) -> Exit<A, E> {
  let cleanup = match outcome((context, resource, &ended), |(input, acquired, exit)| {
    release(input, acquired, exit)
  }) {
    Exit::Success(()) => return ended,
    Exit::Failure(cause) => cause,
  };

  match ended {
    Exit::Success(_) => Exit::Failure(cleanup),
    Exit::Failure(work) => Exit::Failure(Cause::Sequential(Box::new(work), Box::new(cleanup))),
  }
}

#[cfg(feature = "host")]
#[must_use]
fn outcome<Input, A, E>(input: Input, run: impl FnOnce(Input) -> Result<A, E>) -> Exit<A, E> {
  match catch_unwind(AssertUnwindSafe(|| run(input))) {
    Ok(Ok(value)) => Exit::Success(value),
    Ok(Err(error)) => Exit::Failure(Cause::Fail(error)),
    Err(payload) => Exit::Failure(Cause::Die(Defect::Panic(payload))),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  enum ResourceError {
    Use,
    Cleanup,
  }

  #[cfg(feature = "host")]
  #[test]
  fn unwinding_still_releases_once_and_preserves_a_second_panic() {
    let mut phases = Vec::new();
    let Ok(resource) = acquire_release(
      |context: &mut Vec<&str>| {
        context.push("acquire");

        Ok(())
      },
      |context: &mut Vec<&str>, (), exit: &Exit<(), ResourceError>| {
        assert!(matches!(exit, Exit::Failure(Cause::Die(Defect::Panic(_)))));
        context.push("release");

        std::panic::resume_unwind(Box::new("cleanup failed"))
      },
    );
    let ended = resource.scoped_with_context(&mut phases, |context, ()| {
      context.push("use");

      std::panic::resume_unwind(Box::new("body failed"))
    });

    assert_eq!(phases, ["acquire", "use", "release"]);
    assert!(matches!(
      ended,
      Exit::Failure(Cause::Sequential(work, cleanup))
        if matches!((work.as_ref(),cleanup.as_ref()), (Cause::Die(Defect::Panic(_)), Cause::Die(Defect::Panic(_))))
    ));
  }

  #[test]
  fn cleanup_uses_the_context_after_the_body_fails() {
    let mut phases = Vec::new();
    let Ok(resource) = acquire_release(
      |context: &mut Vec<&str>| {
        context.push("acquire");

        Ok(())
      },
      |context: &mut Vec<&str>, (), exit: &Exit<(), ResourceError>| {
        assert!(matches!(
          exit,
          Exit::Failure(Cause::Fail(ResourceError::Use))
        ));
        context.push("release");

        Err(ResourceError::Cleanup)
      },
    );
    let ended = resource.scoped_with_context(&mut phases, |context, ()| {
      context.push("use");

      Exit::Failure(Cause::Fail(ResourceError::Use))
    });

    assert_eq!(phases, ["acquire", "use", "release"]);
    assert!(matches!(
      ended,
      Exit::Failure(Cause::Sequential(work, cleanup))
        if matches!((work.as_ref(),cleanup.as_ref()), (Cause::Fail(ResourceError::Use), Cause::Fail(ResourceError::Cleanup)))
    ));
  }
}

#[cfg(not(feature = "host"))]
#[must_use]
fn outcome<Input, A, E>(input: Input, run: impl FnOnce(Input) -> Result<A, E>) -> Exit<A, E> {
  match run(input) {
    Ok(value) => Exit::Success(value),
    Err(error) => Exit::Failure(Cause::Fail(error)),
  }
}
