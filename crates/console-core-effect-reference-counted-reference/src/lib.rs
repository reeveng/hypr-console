//! Share one local RAII resource while at least one borrower retains it.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::rc::{Rc, Weak};
use console_core_state_machine::portable::Effect;

#[doc = "A live grant to a local service. A new grant always goes through authorization."]
#[derive(Debug, PartialEq, Eq)]
pub struct Lease<T>(Rc<T>);

impl<T> AsRef<T> for Lease<T> {
  fn as_ref(&self) -> &T {
    &self.0
  }
}

#[doc = "Only a weak reference persists between calls. Use a separate slot per"]
#[doc = "authority and check the live permission even if a borrower is still active."]
pub struct Shared<T>(Weak<T>);

impl<T> Default for Shared<T> {
  fn default() -> Self {
    Self(Weak::new())
  }
}

impl<T> Shared<T> {
  #[must_use = "this effect does nothing until it is run"]
  pub fn lease<R: ?Sized, E>(
    &mut self,
    authorize: impl Effect<(), E, R>,
    acquire: impl Effect<T, E, R>,
  ) -> impl Effect<Lease<T>, E, R> {
    move |provider: &mut R| {
      authorize.run(provider)?;

      match self.0.upgrade() {
        Some(active) => Ok(Lease(active)),
        None => {
          let resource = acquire.run(provider)?;
          let active = Rc::new(resource);
          self.0 = Rc::downgrade(&active);
          Ok(Lease(active))
        }
      }
    }
  }

  pub fn idle(&self) -> Result<Option<()>, console_core_state_machine::Never> {
    Ok((self.0.strong_count() == 0).then_some(()))
  }
}
