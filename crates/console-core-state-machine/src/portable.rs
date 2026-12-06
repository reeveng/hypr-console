//! Deferred work that can borrow its inputs and run on freestanding targets.
//! The caller supplies the service when running the effect.

#[must_use]
pub trait Effect<Value, Error, Dependency: ?Sized> {
  fn run(self, dependency: &mut Dependency) -> Result<Value, Error>;
}

pub fn run_shared<'dependency, Value, Error, Dependency: ?Sized>(
  effect: impl Effect<Value, Error, &'dependency Dependency>,
  mut dependency: &'dependency Dependency,
) -> Result<Value, Error> {
  effect.run(&mut dependency)
}

impl<Value, Error, Dependency: ?Sized, Function> Effect<Value, Error, Dependency> for Function
where
  Function: FnOnce(&mut Dependency) -> Result<Value, Error>,
{
  fn run(self, dependency: &mut Dependency) -> Result<Value, Error> {
    self(dependency)
  }
}
