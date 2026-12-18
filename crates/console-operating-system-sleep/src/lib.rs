//! Preserve execution across power loss. A provider must refuse an unsupported
//! target. Restarting commands, logging out and suspending to RAM cannot satisfy
//! this contract. The target type bounds the promise a provider can make.
//!
//! A whole session includes terminal emulators, their scrollback, pseudoterminals,
//! shells, private history and all foreground and background processes. Remote
//! endpoints and physical devices can change while the machine is off.
//!
//! Only a system-wide provider accepts LiveSession. Requested means the OS
//! owns the pending transition and gives no permission to cut power. Committed
//! requires the complete target and its commit record to be flushed.
//! Only boot code that owns restoration implements Restore. Absence means cold
//! boot. Invalid images are errors. Hosted applications resume in place.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_state_machine::portable::Effect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveSession;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
  Requested,
  Committed,
}

pub trait Hibernate {
  type Target;
  type Error;

  fn hibernate(&mut self, target: Self::Target) -> Result<Progress, Self::Error>;
}

#[must_use = "run this request on the provider to begin hibernation"]
pub fn hibernate<Provider: Hibernate>(
  target: Provider::Target,
) -> impl Effect<Progress, Provider::Error, Provider> {
  move |provider: &mut Provider| provider.hibernate(target)
}

pub trait Restore {
  type Target;
  type Error;

  fn restore(&mut self) -> Result<Option<Self::Target>, Self::Error>;
}

#[must_use = "run this request on the provider to claim the saved state"]
pub fn restore<Provider: Restore>()
-> impl Effect<Option<Provider::Target>, Provider::Error, Provider> {
  Provider::restore
}
