//! Typed outcomes and sequential resource acquisition, use, and cleanup.

use alloc::boxed::Box;
use core::fmt;

use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
#[cfg(feature = "host")]
use std::panic::{AssertUnwindSafe, catch_unwind};

use console_core_never::Never;

#[derive(Debug)]
pub enum Defect {
  Panic(Box<dyn Any + Send>),
  ClosedScope,
}

impl fmt::Display for Defect {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Panic(payload) => {
        let message = payload
          .downcast_ref::<&str>()
          .copied()
          .or_else(|| payload.downcast_ref::<String>().map(String::as_str));

        match message {
          Some(text) => write!(to, "panicked: {text}"),
          None => to.write_str("panicked"),
        }
      }
      Self::ClosedScope => to.write_str("the worker was already joined"),
    }
  }
}

#[derive(Debug)]
pub enum Cause<E> {
  Fail(E),
  Die(Defect),
  Interrupt,
  Sequential(Box<Cause<E>>, Box<Cause<E>>),
}

impl<E> Cause<E> {
  pub fn map_error<F>(self, mut map: impl FnMut(E) -> F) -> Result<Cause<F>, Never> {
    enum Pending<E, F> {
      Unvisited(Cause<E>),
      Mapped(Cause<F>),
    }

    enum Work<E, F> {
      Visit(Cause<E>),
      Finish(Cause<F>),
    }

    let mut work = Work::Visit(self);
    let mut pending = Vec::new();

    #[cfg_attr(
      dylint_lib = "explicit054_no_loop",
      expect(
        explicit054_no_loop,
        reason = "each iteration visits or combines one node of the finite owned cause tree"
      )
    )]
    loop {
      work = match work {
        Work::Visit(Cause::Fail(error)) => Work::Finish(Cause::Fail(map(error))),
        Work::Visit(Cause::Die(defect)) => Work::Finish(Cause::Die(defect)),
        Work::Visit(Cause::Interrupt) => Work::Finish(Cause::Interrupt),
        Work::Visit(Cause::Sequential(first, second)) => {
          pending.push(Pending::Unvisited(*second));
          Work::Visit(*first)
        }
        Work::Finish(mapped) => match pending.pop() {
          Some(Pending::Unvisited(second)) => {
            pending.push(Pending::Mapped(mapped));
            Work::Visit(second)
          }
          Some(Pending::Mapped(first)) => {
            Work::Finish(Cause::Sequential(Box::new(first), Box::new(mapped)))
          }
          None => return Ok(mapped),
        },
      };
    }
  }
}

impl<E: fmt::Display> fmt::Display for Cause<E> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Fail(error) => error.fmt(to),
      Self::Die(defect) => defect.fmt(to),
      Self::Interrupt => to.write_str("interrupted"),
      Self::Sequential(first, second) => write!(to, "{first}, then {second}"),
    }
  }
}

#[derive(Debug)]
pub enum Exit<A, E> {
  Success(A),
  Failure(Cause<E>),
}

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
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "Exit carries the outcome of both resource use and cleanup"
    )
  )]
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
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "Exit carries the outcome of both resource use and cleanup"
    )
  )]
  pub fn scoped_with_context<Context, R, A, E>(
    self,
    context: &mut Context,
    run: impl FnOnce(&mut Context, &mut R) -> Exit<A, E>,
  ) -> Exit<A, E>
  where
    Acquire: FnOnce(&mut Context) -> Result<R, E>,
    Release: FnOnce(&mut Context, R, &Exit<A, E>) -> Result<(), E>,
  {
    let mut resource = match outcome(&mut *context, self.acquire) {
      Exit::Success(value) => value,
      Exit::Failure(cause) => return Exit::Failure(cause),
    };
    let body = outcome((&mut *context, &mut resource), |(input, acquired)| {
      Ok::<_, E>(run(input, acquired))
    });
    let ended = match body {
      Exit::Success(exit) => exit,
      Exit::Failure(cause) => Exit::Failure(cause),
    };
    let cleanup = match outcome((context, resource, &ended), |(input, acquired, exit)| {
      (self.release)(input, acquired, exit)
    }) {
      Exit::Success(()) => return ended,
      Exit::Failure(cause) => cause,
    };

    match ended {
      Exit::Success(_) => Exit::Failure(cleanup),
      Exit::Failure(work) => Exit::Failure(Cause::Sequential(Box::new(work), Box::new(cleanup))),
    }
  }
}

#[cfg(feature = "host")]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit records the operation's outcome"
  )
)]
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
        if matches!(*work, Cause::Die(Defect::Panic(_)))
          && matches!(*cleanup, Cause::Die(Defect::Panic(_)))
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
        if matches!(*work, Cause::Fail(ResourceError::Use))
          && matches!(*cleanup, Cause::Fail(ResourceError::Cleanup))
    ));
  }
}

#[cfg(not(feature = "host"))]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "Exit records the operation's outcome"
  )
)]
fn outcome<Input, A, E>(input: Input, run: impl FnOnce(Input) -> Result<A, E>) -> Exit<A, E> {
  match run(input) {
    Ok(value) => Exit::Success(value),
    Err(error) => Exit::Failure(Cause::Fail(error)),
  }
}

#[cfg(all(kani, not(feature = "host")))]
#[path = "../proofs/resource.rs"]
mod proofs;
