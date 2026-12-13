//! Reporting entry points for hosted diagnostics.

use core::fmt;

use console_core_never::Never;
use console_operating_system_error_reporting::{ReportLevel, keep};

#[allow(
  unused_imports,
  reason = "the platform supplies outbox handles when it supports Orbit"
)]
pub use console_operating_system_error_reporting::outbox::*;

pub(super) fn keep_error(module: &str, message: fmt::Arguments<'_>) -> Result<(), Never> {
  keep(ReportLevel::Error, module, message, warn)
}

pub fn keep_crash(unit: &str, message: fmt::Arguments<'_>) -> Result<(), Never> {
  keep(ReportLevel::Fatal, unit, message, warn)
}

fn warn(message: fmt::Arguments<'_>) -> Result<(), Never> {
  crate::warn!("{message}");
  Ok(())
}
