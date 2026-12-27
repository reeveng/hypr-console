//! Poll a caller's descriptors with an optional timeout.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io;

use console_core_effect::portable::Effect;
use console_core_time::Duration;
use console_operating_system_descriptors::wait_sources;
pub use console_operating_system_descriptors::{Conditions, WatchSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
  Ready,
  TimedOut,
  Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
  Idle,
  Readable,
  Failed,
}

impl From<Conditions> for Readiness {
  fn from(flags: Conditions) -> Self {
    const EMPTY: Conditions = Conditions::empty();
    let relevant = flags
      & (Conditions::READABLE | Conditions::FAILED | Conditions::CLOSED | Conditions::INVALID);

    match relevant {
      EMPTY => Self::Idle,
      Conditions::READABLE => Self::Readable,
      _failure => Self::Failed,
    }
  }
}

pub trait Polling {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn wait<'descriptor, Dependency: Polling>(
  descriptors: &mut [WatchSource<'descriptor>],
  timeout: Option<Duration>,
) -> impl Effect<Wake, io::Error, Dependency> {
  move |polling: &mut Dependency| polling.wait(descriptors, timeout)
}

pub struct LocalPolling;

impl Polling for LocalPolling {
  fn wait(
    &mut self,
    descriptors: &mut [WatchSource<'_>],
    timeout: Option<Duration>,
  ) -> io::Result<Wake> {
    match wait_sources(descriptors, timeout.as_ref()) {
      Ok(0) => Ok(Wake::TimedOut),
      Ok(_descriptors_ready) => Ok(Wake::Ready),
      Err(fault) if fault.kind() == std::io::ErrorKind::Interrupted => Ok(Wake::Interrupted),
      Err(fault) => Err(fault),
    }
  }
}
