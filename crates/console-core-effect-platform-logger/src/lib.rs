//! Scoped routing for library diagnostics. Destinations implement the existing logging contract.
#![no_std]
#![forbid(unsafe_code)]

mod file;

pub use file::{FileFailure, FileLogger, FileOutcome};

use console_core_logging::{Effect, LocalLogging, destination_for};
pub use console_core_logging::{LogDestination, Record, Severity};
use console_core_never::Never;
use core::cmp::Ordering;
use core::fmt;

#[derive(Clone, Copy)]
pub struct Settings {
  pub minimum: Severity,
  pub destination: Option<&'static LogDestination>,
}

impl Default for Settings {
  fn default() -> Self {
    Self {
      minimum: Severity::Trace,
      destination: None,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
  pub module: &'static str,
  pub text: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Annotation {
  pub key: &'static str,
  pub value: &'static str,
}

#[derive(Clone, Copy, Default)]
pub struct Annotations([Option<Annotation>; 4]);

impl Annotations {
  #[doc = "Retain the four nearest distinct keys. A nested value shadows its outer value."]
  pub fn insert(&mut self, field: Annotation) -> Result<(), Never> {
    match self
      .0
      .iter_mut()
      .flatten()
      .find(|entry| entry.key == field.key)
    {
      Some(old) => *old = field,
      None => {
        self.0.rotate_right(1);
        let [nearest, ..] = &mut self.0;
        *nearest = Some(field);
      }
    }

    Ok(())
  }
}

impl fmt::Display for Annotations {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    for field in self.0.iter().flatten() {
      write!(out, " {}={:?}", field.key, field.value)?;
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn log<'a>(
  severity: Severity,
  module: &'static str,
  message: fmt::Arguments<'a>,
) -> impl Effect<(), Never, Settings> + 'a {
  move |settings: &mut Settings| {
    let target = match (severity.cmp(&settings.minimum), settings.destination) {
      (Ordering::Less, _) => return Ok(()),
      (Ordering::Greater | Ordering::Equal, Some(destination)) => Some(destination),
      (Ordering::Greater | Ordering::Equal, None) => {
        let Ok(destination) = LocalLogging::run(destination_for(severity));
        destination
      }
    };

    match target {
      None => Ok(()),
      Some(mut destination) => LogDestination::record(Record {
        severity,
        module,
        message,
      })
      .run(&mut destination),
    }
  }
}
