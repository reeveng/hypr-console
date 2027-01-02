//! Screen sharing and negotiated video formats.

use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

mod fragments;
pub use fragments::{Fragments, Resulting};

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 540;

#[must_use]
pub struct ChooseScreen;

#[must_use]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Decode {
  Vp8,
  Vp9,
  H264,
}

impl EffectDependencies for ChooseScreen {
  fn services(&self) -> Result<&'static [Service], Never> {
    #[cfg(feature = "std")]
    return Ok(&[Service::Compositor, Service::Process]);
    #[cfg(not(feature = "std"))]
    Ok(&[Service::Compositor])
  }
}

impl EffectDependencies for Decode {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Process])
  }
}
