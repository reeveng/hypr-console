//! A service constructor is an effect. A layer also keeps its dependencies
//! alive until the consumer returns. Composition uses the caller's stack.
//!
//! ```
//! use console_core_effect::portable::{Effect, Layer, layer};
//! let mut log = String::new();
//! let output = layer::succeed(&mut log);
//! let program = output.provide(|log: &mut &mut String| {
//!   log.push_str("ready");
//!   Ok::<_, console_core_never::Never>(())
//! });
//! let Ok(()) = program.run(&mut ());
//! assert_eq!(log, "ready");
//! ```
//!
//! A missing transitive requirement is a type error.
//!
//! ```compile_fail
//! use console_core_effect::portable::{Effect, Layer, layer};
//! struct Firmware;
//! struct Device;
//! let device = layer::effect(|_: &mut Firmware| Ok::<_, ()>(Device));
//! let program = device.provide(|_: &mut Device| Ok(()));
//! program.run(&mut ()).unwrap();
//! ```

use core::marker::PhantomData;

use super::Effect;

#[doc = "Supply one service for the duration of a program. Implementations defer"]
#[doc = "acquisition until `run` and skip the program if acquisition fails."]
#[must_use]
pub trait Layer<Service, Error, Requirements: ?Sized = ()>: Sized {
  #[doc = "Discharge the program's requirement, leaving only this layer's inputs."]
  #[must_use]
  fn provide<Value>(
    self,
    program: impl Effect<Value, Error, Service>,
  ) -> impl Effect<Value, Error, Requirements>;

  #[doc = "Supply this service to the next constructor. Only the next service is"]
  #[doc = "visible to the program. It is dropped before its dependency."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "layer construction is lazy and failures are returned by the resulting effect"
    )
  )]
  fn then<Next>(
    self,
    next: impl Layer<Next, Error, Service>,
  ) -> impl Layer<Next, Error, Requirements> {
    Chain(self, next, PhantomData)
  }
}

#[doc = "Provide a value already owned by the caller, including a borrowed adapter."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "layer construction is lazy and failures are returned by the resulting effect"
  )
)]
pub fn succeed<Service, Error>(service: Service) -> impl Layer<Service, Error> {
  effect(move |_: &mut ()| Ok(service))
}

#[doc = "Acquire a service when the program starts. Combine sibling constructors"]
#[doc = "with [`Effect::zip`] to share one input. Use [`Effect::map_error`] to"]
#[doc = "translate acquisition errors into the program's error type."]
#[must_use]
#[cfg_attr(
  dylint_lib = "explicit002_infallible_result",
  expect(
    explicit002_infallible_result,
    reason = "layer construction is lazy and failures are returned by the resulting effect"
  )
)]
pub fn effect<Service, Error, Requirements: ?Sized>(
  acquire: impl Effect<Service, Error, Requirements>,
) -> impl Layer<Service, Error, Requirements> {
  Acquire(acquire)
}

struct Acquire<Build>(Build);

impl<S, E, R: ?Sized, Build: Effect<S, E, R>> Layer<S, E, R> for Acquire<Build> {
  fn provide<A>(self, program: impl Effect<A, E, S>) -> impl Effect<A, E, R> {
    program.provide_with(self.0)
  }
}

struct Chain<First, Second, S>(First, Second, PhantomData<fn() -> S>);

impl<S, T, E, R: ?Sized, First, Second> Layer<T, E, R> for Chain<First, Second, S>
where
  First: Layer<S, E, R>,
  Second: Layer<T, E, S>,
{
  fn provide<A>(self, program: impl Effect<A, E, T>) -> impl Effect<A, E, R> {
    self.0.provide(self.1.provide(program))
  }
}
