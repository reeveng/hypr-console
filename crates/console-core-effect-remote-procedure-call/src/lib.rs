//! One authenticated, correlated reply per effect. The provider owns wire
//! formats, deadline enforcement during I/O and receipts for unknown outcomes.
//! Reconcile an uncertain mutation before trying it again.

#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_request::Request;
use console_core_effect_scope::{ScopeError, using};
use console_core_effect_socket::{ByteCount, Connection, Network, connect, disconnect};
pub use console_core_state_machine::identity::{Grant, Operation, Tagged};
use console_core_state_machine::portable::Effect;
use console_core_time::Duration;

pub type Reply<Q> = Tagged<Operation, Result<<Q as Request>::Reply, <Q as Request>::Error>>;

pub trait Transport<Q: Request> {
  type Error;

  fn exchange(
    &mut self,
    grant: Grant,
    call: Tagged<Operation, Q>,
  ) -> Result<Reply<Q>, Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<T, E> {
  Transport(T),
  Stale,
  Remote(E),
}

fn correlated<Q: Request, T>(
  operation: Operation,
  reply: Reply<Q>,
) -> Result<Q::Reply, Failure<T, Q::Error>> {
  (reply.id == operation)
    .then_some(())
    .ok_or(Failure::Stale)?;
  reply.value.map_err(Failure::Remote)
}

#[must_use = "this effect does nothing until it is run"]
pub fn call<Q: Request, P: Transport<Q>>(
  grant: Grant,
  operation: Operation,
  query: Q,
) -> impl Effect<Q::Reply, Failure<P::Error, Q::Error>, P> {
  move |provider: &mut P| {
    let reply = provider
      .exchange(
        grant,
        Tagged {
          id: operation,
          value: query,
        },
      )
      .map_err(Failure::Transport)?;
    correlated::<Q, _>(operation, reply)
  }
}

#[doc = "Use an absolute deadline in the provider's monotonic clock epoch."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
  pub grant: Grant,
  pub operation: Operation,
  pub deadline: Duration,
  pub request_limit: ByteCount,
  pub reply_limit: ByteCount,
}

#[doc = "The provider reserves one connection and enforces byte limits before"]
#[doc = "allocating or sending. Every blocking operation observes cancellation"]
#[doc = "and the same deadline. Disconnect has an independent cleanup bound."]
pub trait Session<Q: Request>: Network {
  #[doc = "Check live authority and cancellation and return current monotonic time."]
  fn check(&mut self, call: Call) -> Result<Duration, Self::Error>;

  #[doc = "Resolve an authorized endpoint with the call's connection deadline."]
  fn endpoint(&mut self, call: Call) -> Result<Self::Endpoint, Self::Error>;

  #[doc = "Authenticate the peer and perform exactly one bounded exchange."]
  fn exchange_on(
    &mut self,
    connection: Connection,
    call: Call,
    query: Q,
  ) -> Result<Reply<Q>, Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Access<E> {
  Expired,
  Provider(E),
}

pub type ScopedFailure<T, E> = ScopeError<Access<T>, Failure<Access<T>, E>>;

impl Call {
  fn check<Q: Request, P: Session<Q>>(self, provider: &mut P) -> Result<(), Access<P::Error>> {
    let now = provider.check(self).map_err(Access::Provider)?;
    (now < self.deadline).then_some(()).ok_or(Access::Expired)
  }

  #[doc = "Check before opening, before dispatch and before delivering the result."]
  #[doc = "Every acquired connection is released on both returned outcomes."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn scoped<Q: Request, P: Session<Q>>(
    self,
    query: Q,
  ) -> impl Effect<Q::Reply, ScopedFailure<P::Error, Q::Error>, P> {
    using(
      move |provider: &mut P| {
        self.check::<Q, P>(provider)?;
        let target = provider.endpoint(self).map_err(Access::Provider)?;
        connect(target).run(provider).map_err(Access::Provider)
      },
      move |connection| {
        move |provider: &mut P| {
          self.check::<Q, P>(provider).map_err(Failure::Transport)?;
          let reply = provider
            .exchange_on(connection, self, query)
            .map_err(|error| Failure::Transport(Access::Provider(error)))?;
          self.check::<Q, P>(provider).map_err(Failure::Transport)?;
          correlated::<Q, _>(self.operation, reply)
        }
      },
      |connection| disconnect(connection).map_error(Access::Provider),
    )
  }
}
