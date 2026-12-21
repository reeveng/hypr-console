//! User-initiated security-key ceremonies. The caller verifies the origin
//! and relying party. The host owns the authenticator and its device path.

#![forbid(unsafe_code)]

use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

pub mod authenticator;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verification {
  Preferred,
  Required,
}

#[derive(Clone, Copy)]
pub struct Challenge<'a> {
  pub relying_party: &'a str,
  pub client_data: &'a [u8],
  pub verification: Verification,
}

#[must_use = "registration requires a security key"]
pub struct Register<'a> {
  pub challenge: Challenge<'a>,
  pub user_id: &'a [u8],
  pub user_name: &'a str,
  pub excluded: &'a [Vec<u8>],
}

#[must_use = "authentication requires a security key"]
pub struct Authenticate<'a> {
  pub challenge: Challenge<'a>,
  pub allowed: &'a [Vec<u8>],
}

pub struct Assertion {
  pub credential: Vec<u8>,
  pub authenticator_data: Vec<u8>,
  pub signature: Vec<u8>,
}

pub struct Registration {
  pub attestation_object: Vec<u8>,
}

pub trait SecurityKeys {
  type Error;

  fn register(&mut self, request: Register<'_>) -> Result<Registration, Self::Error>;

  fn authenticate(&mut self, request: Authenticate<'_>) -> Result<Assertion, Self::Error>;
}

impl EffectDependencies for Register<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Input])
  }
}

impl EffectDependencies for Authenticate<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Input])
  }
}

impl<Host: SecurityKeys> Effect<Registration, Host::Error, Host> for Register<'_> {
  fn run(self, host: &mut Host) -> Result<Registration, Host::Error> {
    host.register(self)
  }
}

impl<Host: SecurityKeys> Effect<Assertion, Host::Error, Host> for Authenticate<'_> {
  fn run(self, host: &mut Host) -> Result<Assertion, Host::Error> {
    host.authenticate(self)
  }
}
