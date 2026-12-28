use console_core_computer_concepts::ByteCount;
use core::num::NonZeroU64;

use super::Grant;
use super::registration::{Close, Name, Sight};
use crate::replication::Device;
use console_core_effect::portable::{Effect, ScopeError, using};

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

pub trait Bluetooth {
  type Error;
  type Peripheral;
  type Profile;

  fn pair(&mut self, peripheral: Self::Peripheral) -> Result<(), Self::Error>;

  fn connect_profile(
    &mut self,
    peripheral: Self::Peripheral,
    profile: Self::Profile,
  ) -> Result<(), Self::Error>;

  fn forget(&mut self, peripheral: Self::Peripheral) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to pair the peripheral"]
pub fn pair<P: Bluetooth>(peripheral: P::Peripheral) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.pair(peripheral)
}

#[must_use = "run the effect to connect the profile"]
pub fn connect_profile<P: Bluetooth>(
  peripheral: P::Peripheral,
  profile: P::Profile,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.connect_profile(peripheral, profile)
}

#[must_use = "run the effect to forget the peripheral"]
pub fn forget<P: Bluetooth>(peripheral: P::Peripheral) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.forget(peripheral)
}

pub trait Peers {
  type Error;
  type Identity;
  type Scope;

  fn confirm_peer(&mut self, identity: Self::Identity) -> Result<Device, Self::Error>;

  fn share(
    &mut self,
    device: Device,
    grant: Grant,
    scope: Self::Scope,
  ) -> Result<Grant, Self::Error>;

  fn revoke(&mut self, grant: Grant) -> Result<(), Self::Error>;

  fn effective(&mut self, name: Name) -> Result<Sight, Self::Error>;

  fn release(&mut self, name: Name) -> Result<Close, Self::Error>;
}

#[must_use = "run the effect to confirm the peer identity"]
pub fn confirm_peer<P: Peers>(identity: P::Identity) -> impl Effect<Device, P::Error, P> {
  move |provider: &mut P| provider.confirm_peer(identity)
}

#[must_use = "run the effect to delegate access"]
pub fn share<P: Peers>(
  device: Device,
  grant: Grant,
  scope: P::Scope,
) -> impl Effect<Grant, P::Error, P> {
  move |provider: &mut P| provider.share(device, grant, scope)
}

#[must_use = "run the effect to revoke access"]
pub fn revoke<P: Peers>(grant: Grant) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.revoke(grant)
}

#[must_use = "run the effect to read the grant in force"]
pub fn effective<P: Peers>(name: Name) -> impl Effect<Sight, P::Error, P> {
  move |provider: &mut P| provider.effective(name)
}

#[must_use = "run the effect to close the latest registration"]
pub fn release<P: Peers>(name: Name) -> impl Effect<Close, P::Error, P> {
  move |provider: &mut P| provider.release(name)
}
