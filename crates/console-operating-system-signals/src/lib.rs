//! Stop requests and forwarding for hosted services.
#![forbid(unsafe_code)]

use console_core_never::Never;
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
  Requested,
  No,
}

#[doc = "The provider owns process-wide registration. A wakeup is owned by the caller."]
pub trait StopSignals {
  type Error;

  fn catch_stops(&mut self) -> Result<(), Self::Error>;

  fn forward_stops_to(&mut self, process: i32) -> Result<(), Self::Error>;

  fn clear_stop_receiver(&mut self) -> Result<(), Never>;

  fn stop_pipe(&mut self) -> io::Result<io::PipeReader>;

  fn stop_state(&self) -> Result<Stop, Never>;

  fn reset_stop(&mut self) -> Result<(), Never>;
}

#[cfg(unix)]
pub use console_operating_system_unix_signals::{
  Handler, STOPPING, Signal, SignalError, install_handler, restore_default,
};

#[cfg(unix)]
mod local {
  use super::{SignalError, Stop, StopSignals};
  use console_core_never::Never;
  use std::io;

  pub struct LocalSignals;

  impl StopSignals for LocalSignals {
    type Error = SignalError;

    fn catch_stops(&mut self) -> Result<(), SignalError> {
      console_operating_system_unix_signals::catch_stops()
    }

    fn forward_stops_to(&mut self, process: i32) -> Result<(), SignalError> {
      console_operating_system_unix_signals::forward_stops_to(process)
    }

    fn clear_stop_receiver(&mut self) -> Result<(), Never> {
      console_operating_system_unix_signals::clear_stop_receiver()
    }

    fn stop_pipe(&mut self) -> io::Result<io::PipeReader> {
      console_operating_system_unix_signals::stop_pipe()
    }

    fn stop_state(&self) -> Result<Stop, Never> {
      let Ok(state) = console_operating_system_unix_signals::stop_state();
      Ok(match state {
        console_operating_system_unix_signals::Stop::Requested => Stop::Requested,
        console_operating_system_unix_signals::Stop::No => Stop::No,
      })
    }

    fn reset_stop(&mut self) -> Result<(), Never> {
      console_operating_system_unix_signals::reset_stop()
    }
  }

  pub fn catch_stops() -> Result<(), SignalError> {
    LocalSignals.catch_stops()
  }

  pub fn forward_stops_to(process: i32) -> Result<(), SignalError> {
    LocalSignals.forward_stops_to(process)
  }

  pub fn clear_stop_receiver() -> Result<(), Never> {
    LocalSignals.clear_stop_receiver()
  }

  pub fn stop_pipe() -> io::Result<io::PipeReader> {
    LocalSignals.stop_pipe()
  }

  pub fn stop_state() -> Result<Stop, Never> {
    LocalSignals.stop_state()
  }

  pub fn reset_stop() -> Result<(), Never> {
    LocalSignals.reset_stop()
  }
}

#[cfg(unix)]
pub use local::{
  LocalSignals, catch_stops, clear_stop_receiver, forward_stops_to, reset_stop, stop_pipe,
  stop_state,
};
