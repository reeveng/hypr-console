//! Requests for the local audio streams of a call.

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

#[must_use]
pub struct Listen;

#[must_use]
pub struct Speak;

impl EffectDependencies for Listen {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Audio, Service::Process])
  }
}

impl EffectDependencies for Speak {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Audio, Service::Process])
  }
}
