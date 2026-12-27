//! Single-use effects and service layers for borrowed inputs and freestanding targets.
//!
//! Service traits identify requirements. Use [`Effect::requiring`] to select a
//! field of a larger environment, or [`Layer::provide`] to construct it once
//! for the whole program. Both defer all work until [`Effect::run`].
//!
//! Use [`Provides`] when callers should name a role without knowing which
//! field implements it. Each tag selects one statically typed borrow.
//!
//! ```compile_fail
//! use console_core_effect::portable::{Effect, service};
//! struct Journal;
//! struct NoJournal;
//! let write = service(Journal, |_: &mut String| Ok::<_, ()>(()));
//! write.run(&mut NoJournal).unwrap();
//! ```

pub use console_core_state_machine::portable::*;
pub use console_core_state_machine::{RestorableMachine, SingleEffectMachine, SingleTransition};
pub use console_core_state_machine::{handoff, sequence};

pub mod layer;
pub use layer::Layer;

#[doc = "A statically checked service slot in an environment. A unit struct"]
#[doc = "can distinguish two roles backed by the same service type."]
pub trait Provides<Tag> {
  type Service: ?Sized;

  fn service(&mut self, tag: Tag) -> Result<&mut Self::Service, console_core_never::Never>;
}

#[doc = "Run a service operation in any environment that provides its tag."]
#[must_use]
pub fn service<Tag, Environment: Provides<Tag> + ?Sized, Value, Error>(
  tag: Tag,
  operation: impl Effect<Value, Error, Environment::Service>,
) -> impl Effect<Value, Error, Environment> {
  operation.requiring(move |environment: &mut Environment| {
    let Ok(selected) = environment.service(tag);

    selected
  })
}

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
#[must_use]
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
      |owner| acquire.run(owner).map_err(|error| Err(ScopeError::Acquire(error))),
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
