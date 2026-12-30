//! Typed services whose acquisition and release belong to one scope.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use console_core_never::Never;

pub use console_program_lifetime_context::Context;
use console_program_lifetime_resource::{Exit, Resource, acquire_release};

#[doc = "A recipe for providing a scoped service."]
pub struct Layer<Acquire, Release> {
  resource: Resource<Acquire, Release>,
}

#[doc = "Two layers that acquire in dependency order and release in reverse order."]
pub struct Merged<Upstream, Downstream> {
  upstream: Upstream,
  downstream: Downstream,
}

impl<Acquire, Release> Layer<Acquire, Release> {
  #[doc = "Build a layer whose release receives the program's exit."]
  pub fn scoped(acquire: Acquire, release: Release) -> Result<Self, Never> {
    let Ok(resource) = acquire_release(acquire, release);

    Ok(Self { resource })
  }

  #[doc = "Provide this layer to a dependent layer and retain both services for use."]
  #[doc = "The dependent acquisition receives the original requirements and this layer's Context."]
  pub fn provide_merge<AcquireNext, ReleaseNext>(
    self,
    downstream: Layer<AcquireNext, ReleaseNext>,
  ) -> Result<Merged<Self, Layer<AcquireNext, ReleaseNext>>, Never> {
    Ok(Merged {
      upstream: self,
      downstream,
    })
  }

  #[doc = "Acquire the service, run the program with it, and release it before returning."]
  #[must_use]
  pub fn provide<Requirements, Service, A, E>(
    self,
    requirements: &mut Requirements,
    run: impl FnOnce(&mut Requirements, Context<&Service>) -> Exit<A, E>,
  ) -> Exit<A, E>
  where
    Acquire: FnOnce(&mut Requirements) -> Result<Service, E>,
    Release: FnOnce(Service, &Exit<A, E>) -> Result<(), E>,
  {
    self.resource.scoped(requirements, |input, service| {
      let Ok(context) = Context::borrowed(service);
      run(input, context)
    })
  }
}

impl<Acquire, Release, AcquireNext, ReleaseNext>
  Merged<Layer<Acquire, Release>, Layer<AcquireNext, ReleaseNext>>
{
  #[doc = "Run with both services and retain acquisition, body, and cleanup failures in order."]
  #[must_use]
  pub fn provide<Requirements, Service, Next, A, E>(
    self,
    requirements: &mut Requirements,
    run: impl FnOnce(&mut Requirements, Context<(&Service, &mut Next)>) -> Exit<A, E>,
  ) -> Exit<A, E>
  where
    Acquire: FnOnce(&mut Requirements) -> Result<Service, E>,
    Release: FnOnce(Service, &Exit<A, E>) -> Result<(), E>,
    AcquireNext: FnOnce(&mut (&mut Requirements, Context<&Service>)) -> Result<Next, E>,
    ReleaseNext: FnOnce(Next, &Exit<A, E>) -> Result<(), E>,
  {
    self.upstream.provide(requirements, |input, context| {
      self.downstream.resource.scoped(
        &mut (input, context),
        |(merged_input, upstream_context), next| {
          let Ok(upstream) = upstream_context.service();
          let Ok(upstream_service) = Context::borrowed(upstream);
          let Ok(services) = upstream_service.with(next);

          run(merged_input, services)
        },
      )
    })
  }
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;

  use console_program_lifetime_resource::Cause;

  use super::*;

  #[derive(Debug)]
  enum LayerError {
    Downstream,
  }

  #[test]
  fn a_failed_dependent_acquisition_releases_the_upstream_service() {
    let upstream_released = Cell::new(false);
    let downstream_released = Cell::new(false);
    let ran = Cell::new(false);
    let Ok(upstream) = Layer::scoped(
      |_: &mut ()| Ok("upstream"),
      |service, exit: &Exit<(), LayerError>| {
        assert_eq!(service, "upstream");
        assert!(matches!(
          exit,
          Exit::Failure(Cause::Fail(LayerError::Downstream))
        ));
        upstream_released.set(true);

        Ok(())
      },
    );
    let Ok(downstream) = Layer::scoped(
      |(_, context): &mut (&mut (), Context<&&str>)| -> Result<(), LayerError> {
        let Ok(service) = context.service();
        assert_eq!(*service, "upstream");

        Err(LayerError::Downstream)
      },
      |(), _exit: &Exit<(), LayerError>| {
        downstream_released.set(true);

        Ok(())
      },
    );
    let Ok(merged) = upstream.provide_merge(downstream);
    let ended = merged.provide(&mut (), |_, _| {
      ran.set(true);

      Exit::Success(())
    });

    assert!(matches!(
      ended,
      Exit::Failure(Cause::Fail(LayerError::Downstream))
    ));
    assert!(upstream_released.get());
    assert!(!downstream_released.get());
    assert!(!ran.get());
  }
}
