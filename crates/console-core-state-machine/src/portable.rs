//! Deferred work that can borrow its inputs and run on freestanding targets.
//! The caller supplies the service when running the effect.
//! Combinators borrow the same service for each step and need no allocator.
//! A caller can supply a fixed buffer. Exhaustion leaves the buffer intact.
//!
//! ```
//! use console_core_state_machine::portable::Effect;
//!
//! fn write<'a>(input: &'a [u8]) -> impl Effect<(), &'static str, &'a mut [u8]> {
//!   move |buffer: &mut &'a mut [u8]| {
//!     let destination = buffer.get_mut(..input.len()).ok_or("full")?;
//!     destination.copy_from_slice(input);
//!     Ok(())
//!   }
//! }
//!
//! let mut fixed = [0; 3];
//! assert_eq!(write(b"abc").provide_service(&mut fixed).run(&mut ()), Ok(()));
//! assert_eq!(write(b"abcd").provide_service(&mut fixed).run(&mut ()), Err("full"));
//! assert_eq!(&fixed, b"abc");
//! ```

#[must_use]
pub trait Effect<Value, Error, Dependency: ?Sized> {
  fn run(self, dependency: &mut Dependency) -> Result<Value, Error>;

  #[doc = "Bind an owned service, including a borrowed adapter, without running the program."]
  #[must_use]
  fn provide_service(self, service: Dependency) -> impl Effect<Value, Error, ()>
  where
    Self: Sized,
    Dependency: Sized,
  {
    self.provide_with(move |_: &mut ()| Ok(service))
  }

  #[doc = "Acquire one provider for this entire program when it runs. The resulting"]
  #[doc = "effect requires only the constructor's inputs. A failed acquisition skips"]
  #[doc = "the program, and the provider is dropped on either program outcome."]
  #[must_use]
  fn provide_with<Requirements: ?Sized>(
    self,
    acquire: impl Effect<Dependency, Error, Requirements>,
  ) -> impl Effect<Value, Error, Requirements>
  where
    Self: Sized,
    Dependency: Sized,
  {
    self.provide_scoped(acquire, |_, service, result| {
      drop(service);
      result
    })
  }

  #[doc = "Construct a default service once per execution."]
  #[must_use]
  fn provide_default(self) -> impl Effect<Value, Error, ()>
  where
    Self: Sized,
    Dependency: Default + Sized,
  {
    self.provide_with(|_: &mut ()| Ok(Dependency::default()))
  }

  #[doc = "Release the owned provider on either returned outcome. Supply the"]
  #[doc = "original requirements to cleanup so the owner can join workers or"]
  #[doc = "return a handle. Use the hosted resource API for panic capture."]
  #[must_use]
  fn provide_scoped<Requirements: ?Sized>(
    self,
    acquire: impl Effect<Dependency, Error, Requirements>,
    release: impl FnOnce(&mut Requirements, Dependency, Result<Value, Error>) -> Result<Value, Error>,
  ) -> impl Effect<Value, Error, Requirements>
  where
    Self: Sized,
    Dependency: Sized,
  {
    move |requirements: &mut Requirements| {
      let Ok(result) = crate::scope::run(
        requirements,
        |input| acquire.run(input).map_err(Err),
        |_, service| self.run(service),
        release,
      );

      result
    }
  }

  #[doc = "Pass this borrowed recipe to a function that composes or interprets it."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit002_infallible_result",
    expect(
      explicit002_infallible_result,
      reason = "a pipe forwards the chosen operation's output type, including deferred effects"
    )
  )]
  fn pipe<Output>(self, apply: impl FnOnce(Self) -> Output) -> Output
  where
    Self: Sized,
  {
    apply(self)
  }

  #[must_use]
  fn map<Output>(
    self,
    transform: impl FnOnce(Value) -> Output,
  ) -> impl Effect<Output, Error, Dependency>
  where
    Self: Sized,
  {
    move |services: &mut Dependency| self.run(services).map(transform)
  }

  #[must_use]
  fn map_error<Fault>(
    self,
    transform: impl FnOnce(Error) -> Fault,
  ) -> impl Effect<Value, Fault, Dependency>
  where
    Self: Sized,
  {
    move |services: &mut Dependency| self.run(services).map_err(transform)
  }

  #[must_use]
  fn and_then<Output, Next>(
    self,
    next: impl FnOnce(Value) -> Next,
  ) -> impl Effect<Output, Error, Dependency>
  where
    Self: Sized,
    Next: Effect<Output, Error, Dependency>,
  {
    move |services: &mut Dependency| {
      let value = self.run(services)?;

      next(value).run(services)
    }
  }

  #[must_use]
  fn catch_error<Fault, Next>(
    self,
    recover: impl FnOnce(Error) -> Next,
  ) -> impl Effect<Value, Fault, Dependency>
  where
    Self: Sized,
    Next: Effect<Value, Fault, Dependency>,
  {
    move |services: &mut Dependency| match self.run(services) {
      Ok(value) => Ok(value),
      Err(error) => recover(error).run(services),
    }
  }

  #[must_use]
  fn zip<Output>(
    self,
    other: impl Effect<Output, Error, Dependency>,
  ) -> impl Effect<(Value, Output), Error, Dependency>
  where
    Self: Sized,
  {
    self.and_then(move |first| other.map(move |second| (first, second)))
  }

  #[doc = "Lend the operation one service from a larger environment."]
  #[must_use]
  fn requiring<Services: ?Sized>(
    self,
    select: impl FnOnce(&mut Services) -> &mut Dependency,
  ) -> impl Effect<Value, Error, Services>
  where
    Self: Sized,
  {
    move |services: &mut Services| self.run(select(services))
  }

  #[doc = "Carry a fallible provider's reply back to a deterministic machine handler."]
  #[must_use]
  fn result(self) -> impl Effect<Result<Value, Error>, crate::Never, Dependency>
  where
    Self: Sized,
  {
    move |services: &mut Dependency| Ok(self.run(services))
  }
}

#[must_use = "run the effect to obtain the supplied result"]
pub fn from_result<Value, Error, Dependency: ?Sized>(
  result: Result<Value, Error>,
) -> impl Effect<Value, Error, Dependency> {
  move |_: &mut Dependency| result
}

#[must_use = "the recipe is built when the effect runs"]
pub fn suspend<Value, Error, Dependency: ?Sized, Work>(
  make: impl FnOnce() -> Work,
) -> impl Effect<Value, Error, Dependency>
where
  Work: Effect<Value, Error, Dependency>,
{
  move |services: &mut Dependency| make().run(services)
}

#[doc = "Run each step in order, reusing the supplied service and stopping on the first failure."]
#[must_use = "the steps run when the effect is given a service"]
pub fn try_fold<State, Error, Dependency: ?Sized, Item, Work>(
  items: impl IntoIterator<Item = Item>,
  initial: State,
  mut step: impl FnMut(State, Item) -> Work,
) -> impl Effect<State, Error, Dependency>
where
  Work: Effect<State, Error, Dependency>,
{
  move |services: &mut Dependency| {
    let mut state = initial;

    for item in items {
      let next = step(state, item).run(services)?;
      state = next;
    }

    Ok(state)
  }
}

#[doc = "Run a synchronous release effect on an abandoned owner. Call directly in Drop with self and a literal explaining why release must finish before the owner disappears."]
#[doc = "Release guards first. The effect must consume or disarm the resource so explicit shutdown and fallback cannot both release it."]
pub fn run_on_drop<Value, Error, Owner: ?Sized>(
  effect: impl Effect<Value, Error, Owner>,
  owner: &mut Owner,
  _reason: &'static str,
) -> Result<Value, Error> {
  effect.run(owner)
}

pub fn run_shared<'dependency, Value, Error, Dependency: ?Sized>(
  effect: impl Effect<Value, Error, &'dependency Dependency>,
  dependency: &'dependency Dependency,
) -> Result<Value, Error> {
  effect.provide_service(dependency).run(&mut ())
}

impl<Value, Error, Dependency: ?Sized, Function> Effect<Value, Error, Dependency> for Function
where
  Function: FnOnce(&mut Dependency) -> Result<Value, Error>,
{
  fn run(self, dependency: &mut Dependency) -> Result<Value, Error> {
    self(dependency)
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;

  #[derive(Debug, PartialEq, Eq)]
  struct Rejected;

  #[test]
  fn a_portable_pipe_uses_borrowed_inputs_and_returns_the_failure_as_a_reply() {
    let readings = [3_u32, 7, 11];
    let mut machine = (0_u32, 20_u32);
    let read = try_fold(&readings, 0_u32, |total, reading| {
      move |used: &mut u32| {
        *used = used.within_limits_add(1);
        match *reading {
          7 => Err(Rejected),
          value => Ok(total.within_limits_add(value)),
        }
      }
    })
    .pipe(|work| work.requiring(|services: &mut (u32, u32)| &mut services.0))
    .result();
    let Ok(reply) = read.run(&mut machine);

    assert_eq!(reply, Err(Rejected));
    assert_eq!(machine, (2, 20));
  }
}
