//! Run fixed request batches with a reply for every position.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_request::{Request, Resolver};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

#[doc = "A failed request does not discard other replies or skip their checks."]
#[must_use = "this effect does nothing until it is run"]
pub fn batch<Q: Request, R: Resolver<Q> + ?Sized, const N: usize>(
  requests: [Q; N],
) -> impl Effect<[Result<Q::Reply, Q::Error>; N], Never, R> {
  move |resolver: &mut R| Ok(requests.map(move |query| resolver.resolve(query)))
}

#[doc = "Convert a service that accepts a request as data into a resolver."]
pub struct Handler<F>(pub F);

impl<Q: Request, F: FnMut(Q) -> Result<Q::Reply, Q::Error>> Resolver<Q> for Handler<F> {
  fn resolve(&mut self, query: Q) -> Result<Q::Reply, Q::Error> {
    (self.0)(query)
  }
}
