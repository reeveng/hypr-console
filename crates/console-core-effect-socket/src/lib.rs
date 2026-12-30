//! Connect, transfer and release on a caller-granted network.
#![no_std]
#![forbid(unsafe_code)]

pub use console_core_computer_concepts::ByteCount;
use console_core_effect_scope::{ScopeError, using};
use console_core_state_machine::portable::Effect;
use core::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Connection(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Read {
  Bytes(NonZeroU64),
  Closed,
}

pub trait Network {
  type Error;
  type Endpoint;

  fn connect(&mut self, endpoint: Self::Endpoint) -> Result<Connection, Self::Error>;

  fn send(&mut self, connection: Connection, bytes: &[u8]) -> Result<ByteCount, Self::Error>;

  fn receive(&mut self, connection: Connection, into: &mut [u8]) -> Result<Read, Self::Error>;

  fn disconnect(&mut self, connection: Connection) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to open the connection"]
pub fn connect<P: Network>(endpoint: P::Endpoint) -> impl Effect<Connection, P::Error, P> {
  move |provider: &mut P| provider.connect(endpoint)
}

#[must_use = "disconnect when the session returns"]
pub fn with_connection<P: Network, Value, BodyError, Work>(
  endpoint: P::Endpoint,
  body: impl FnOnce(Connection) -> Work,
) -> impl Effect<Value, ScopeError<P::Error, BodyError>, P>
where
  Work: Effect<Value, BodyError, P>,
{
  using(connect(endpoint), body, disconnect)
}

#[must_use = "run the effect to send bytes"]
pub fn send<P: Network>(
  connection: Connection,
  bytes: &[u8],
) -> impl Effect<ByteCount, P::Error, P> {
  move |provider: &mut P| provider.send(connection, bytes)
}

#[must_use = "run the effect to receive bytes"]
pub fn receive<P: Network>(
  connection: Connection,
  into: &mut [u8],
) -> impl Effect<Read, P::Error, P> {
  move |provider: &mut P| provider.receive(connection, into)
}

#[must_use = "run the effect to close the connection"]
pub fn disconnect<P: Network>(connection: Connection) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.disconnect(connection)
}
