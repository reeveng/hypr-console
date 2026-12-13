//! Queue severe reports on hosts with an Orbit outbox.

use std::fmt;

use console_core_never::Never;

#[cfg(target_os = "linux")]
mod orbit;

pub mod outbox {
  #[cfg(target_os = "linux")]
  pub use super::orbit::{Destination, LocalOrbit, OrbitServices, Outbox};
}

pub enum ReportLevel {
  Error,
  Fatal,
}

pub fn keep(
  level: ReportLevel,
  module: &str,
  message: fmt::Arguments<'_>,
  warn: impl Fn(fmt::Arguments<'_>) -> Result<(), Never>,
) -> Result<(), Never> {
  cfg_select! {
    target_os = "linux" => orbit::keep(level, module, message, warn),
    _ => {
      let _ = (level, module, message, warn);
      Ok(())
    }
  }
}
