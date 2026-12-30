//! Typed queries and their deferred dispatch to a supplied resolver.

#![no_std]
#![forbid(unsafe_code)]

use console_core_state_machine::portable::Effect;

pub trait Request {
  type Reply;
  type Error;
}

pub trait Resolver<Q: Request> {
  #[doc = "Validate the caller's authority on each dispatch."]
  fn resolve(&mut self, query: Q) -> Result<Q::Reply, Q::Error>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<Q: Request, R: Resolver<Q> + ?Sized>(query: Q) -> impl Effect<Q::Reply, Q::Error, R> {
  move |resolver: &mut R| resolver.resolve(query)
}
