use super::Grant;
use super::registration::{Close, Name, Sight};
use crate::replication::Device;
use console_core_effect::portable::Effect;

pub use console_core_effect::socket::*;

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

pub trait PeerConfirmation {
  type Error;
  type Identity;

  fn confirm_peer(&mut self, identity: Self::Identity) -> Result<Device, Self::Error>;
}

pub trait GrantDelegation {
  type Error;
  type Scope;

  fn share(
    &mut self,
    device: Device,
    grant: Grant,
    scope: Self::Scope,
  ) -> Result<Grant, Self::Error>;
}

pub trait GrantRevocation {
  type Error;

  fn revoke(&mut self, grant: Grant) -> Result<(), Self::Error>;
}

pub trait GrantInspection {
  type Error;

  fn effective(&mut self, name: Name) -> Result<Sight, Self::Error>;
}

pub trait RegistrationRelease {
  type Error;

  fn release(&mut self, name: Name) -> Result<Close, Self::Error>;
}

#[must_use = "run the effect to confirm the peer identity"]
pub fn confirm_peer<P: PeerConfirmation>(
  identity: P::Identity,
) -> impl Effect<Device, P::Error, P> {
  move |provider: &mut P| provider.confirm_peer(identity)
}

#[must_use = "run the effect to delegate access"]
pub fn share<P: GrantDelegation>(
  device: Device,
  grant: Grant,
  scope: P::Scope,
) -> impl Effect<Grant, P::Error, P> {
  move |provider: &mut P| provider.share(device, grant, scope)
}

#[must_use = "run the effect to revoke access"]
pub fn revoke<P: GrantRevocation>(grant: Grant) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.revoke(grant)
}

#[must_use = "run the effect to read the grant in force"]
pub fn effective<P: GrantInspection>(name: Name) -> impl Effect<Sight, P::Error, P> {
  move |provider: &mut P| provider.effective(name)
}

#[must_use = "run the effect to close the latest registration"]
pub fn release<P: RegistrationRelease>(name: Name) -> impl Effect<Close, P::Error, P> {
  move |provider: &mut P| provider.release(name)
}
