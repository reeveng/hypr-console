//! A connection names a transport, not a trusted peer. Authentication binds
//! that connection to a device before the directory can offer services.

use super::connectivity::Connection;
use super::identity::{Device, Grant};
use console_core_computer_concepts::ByteCount;
use console_core_effect::portable::{Effect, ScopeError, using};
use core::num::NonZeroU32;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Interface(pub u64);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Status {
  Down,
  Connecting,
  Local,
  Routed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Profile {
  pub interface: Interface,
  pub network: Grant,
  pub credential: Option<Grant>,
}

pub trait Links {
  type Error;

  fn available(&mut self, interface: Interface, index: u32)
  -> Result<Option<Grant>, Self::Error>;

  fn join(&mut self, profile: Profile) -> Result<Status, Self::Error>;

  fn status(&mut self, interface: Interface) -> Result<Status, Self::Error>;

  fn leave(&mut self, interface: Interface) -> Result<(), Self::Error>;
}

#[must_use = "enumerate networks visible on the selected interface"]
pub fn available<P: Links>(
  interface: Interface,
  index: u32,
) -> impl Effect<Option<Grant>, P::Error, P> {
  move |provider: &mut P| provider.available(interface, index)
}

#[must_use = "apply the selected network profile"]
pub fn join<P: Links>(profile: Profile) -> impl Effect<Status, P::Error, P> {
  move |provider: &mut P| provider.join(profile)
}

#[must_use = "observe the interface after configuration"]
pub fn status<P: Links>(interface: Interface) -> impl Effect<Status, P::Error, P> {
  move |provider: &mut P| provider.status(interface)
}

#[must_use = "leave the network"]
pub fn leave<P: Links>(interface: Interface) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.leave(interface)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Listener(pub u64);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Session {
  pub device: Device,
  pub channel: Grant,
}

pub trait NameResolution {
  type Endpoint;
  type Error;

  fn resolve(&mut self, name: &str, index: u32) -> Result<Option<Self::Endpoint>, Self::Error>;
}

pub trait Listening {
  type Endpoint;
  type Error;

  fn listen(
    &mut self,
    endpoint: Self::Endpoint,
    limit: NonZeroU32,
  ) -> Result<Listener, Self::Error>;

  fn accept(&mut self, listener: Listener) -> Result<Option<Connection>, Self::Error>;

  fn close(&mut self, listener: Listener) -> Result<(), Self::Error>;
}

pub trait PeerAuthentication {
  type Error;

  fn authenticate(
    &mut self,
    connection: Connection,
    identity: Grant,
  ) -> Result<Session, Self::Error>;
}

#[must_use = "resolve one authorized address"]
pub fn resolve<P: NameResolution>(
  name: &str,
  index: u32,
) -> impl Effect<Option<P::Endpoint>, P::Error, P> {
  move |provider: &mut P| provider.resolve(name, index)
}

#[must_use = "bound pending connections on this endpoint"]
pub fn listen<P: Listening>(
  endpoint: P::Endpoint,
  limit: NonZeroU32,
) -> impl Effect<Listener, P::Error, P> {
  move |provider: &mut P| provider.listen(endpoint, limit)
}

#[doc = "Run the body on the open handle and release it on success or failure."]
#[must_use]
pub fn with_listener<P: Listening, Value, BodyError, Work>(
  endpoint: P::Endpoint,
  limit: NonZeroU32,
  body: impl FnOnce(Listener) -> Work,
) -> impl Effect<Value, ScopeError<P::Error, BodyError>, P>
where
  Work: Effect<Value, BodyError, P>,
{
  using(listen(endpoint, limit), body, close)
}

#[must_use = "take the next ready connection"]
pub fn accept<P: Listening>(listener: Listener) -> impl Effect<Option<Connection>, P::Error, P> {
  move |provider: &mut P| provider.accept(listener)
}

#[must_use = "stop accepting connections"]
pub fn close<P: Listening>(listener: Listener) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.close(listener)
}

#[must_use = "establish a protected session and report the authenticated peer"]
pub fn authenticate<P: PeerAuthentication>(
  connection: Connection,
  identity: Grant,
) -> impl Effect<Session, P::Error, P> {
  move |provider: &mut P| provider.authenticate(connection, identity)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Datagram<Endpoint> {
  pub source: Endpoint,
  pub length: ByteCount,
}

pub trait Datagrams {
  type Endpoint;
  type Error;

  fn send_to(&mut self, destination: Self::Endpoint, packet: &[u8]) -> Result<(), Self::Error>;

  fn receive_from(&mut self, buffer: &mut [u8]) -> Result<Datagram<Self::Endpoint>, Self::Error>;
}

#[must_use = "send a complete datagram"]
pub fn send_to<P: Datagrams>(
  destination: P::Endpoint,
  packet: &[u8],
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.send_to(destination, packet)
}

#[must_use = "receive one complete datagram or report a short buffer"]
pub fn receive_from<P: Datagrams>(
  buffer: &mut [u8],
) -> impl Effect<Datagram<P::Endpoint>, P::Error, P> {
  move |provider: &mut P| provider.receive_from(buffer)
}
