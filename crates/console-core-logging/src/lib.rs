//! Library diagnostics carry a severity, the source module, and a message.
//! Hosted programs write warnings and errors to stderr by default, which
//! systemd services can collect in the journal. A host can install a destination and
//! choose its minimum severity at startup. The first installation wins.
//! Freestanding builds supply a destination when running `LogDestination::record`.

#![no_std]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

#[cfg(any(feature = "std", test))]
extern crate std;

#[cfg(feature = "std")]
pub mod orbit;

use console_core_never::Never;
pub use console_core_state_machine::portable::{Effect, run_shared};
use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
  Trace,
  Debug,
  Info,
  Warning,
  Error,
}

impl fmt::Display for Severity {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    to.write_str(match self {
      Self::Trace => "trace",
      Self::Debug => "debug",
      Self::Info => "info",
      Self::Warning => "warning",
      Self::Error => "error",
    })
  }
}

pub struct Record<'a> {
  pub severity: Severity,
  pub module: &'static str,
  pub message: fmt::Arguments<'a>,
}

impl fmt::Display for Record<'_> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(to, "{} {}: {}", self.severity, self.module, self.message)
  }
}

pub struct LogDestination {
  pub minimum: Severity,
  pub write: fn(Record<'_>),
}

impl LogDestination {
  #[must_use = "this effect does nothing until it is run"]
  pub fn record<'destination>(record: Record<'_>) -> impl Effect<(), Never, &'destination Self> {
    move |destination: &mut &'destination Self| match ::core::cmp::PartialOrd::partial_cmp(
      &(record.severity),
      &(destination.minimum),
    ) {
      Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {
        emit(record).run(destination)
      }
      Some(::core::cmp::Ordering::Less) | None => Ok(()),
    }
  }
}

#[cfg(all(feature = "std", target_has_atomic = "ptr"))]
#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  expect(
    explicit044_no_ambient_value,
    reason = "libraries emit diagnostics to the one destination the process host installs at startup"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the host installs one diagnostic destination for all the libraries in its process"
  )
)]
static INSTALLED: std::sync::OnceLock<&'static LogDestination> = std::sync::OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlreadyInstalled;

impl fmt::Display for AlreadyInstalled {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    to.write_str("a logging destination is already installed")
  }
}

impl core::error::Error for AlreadyInstalled {}

pub trait Destinations {
  fn selected(&mut self, severity: Severity) -> Result<Option<&'static LogDestination>, Never>;

  #[cfg(all(feature = "std", target_has_atomic = "ptr"))]
  fn install(&mut self, destination: &'static LogDestination) -> Result<(), AlreadyInstalled>;
}

pub struct LocalLogging;

impl LocalLogging {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_service(Self).run(&mut ())
  }
}

impl Destinations for LocalLogging {
  fn selected(&mut self, severity: Severity) -> Result<Option<&'static LogDestination>, Never> {
    #[cfg(all(feature = "std", target_has_atomic = "ptr"))]
    let destination = INSTALLED.get().copied().or(DEFAULT);
    #[cfg(not(all(feature = "std", target_has_atomic = "ptr")))]
    let destination = DEFAULT;

    Ok(destination.reject(|available| severity < available.minimum))
  }

  #[cfg(all(feature = "std", target_has_atomic = "ptr"))]
  fn install(&mut self, destination: &'static LogDestination) -> Result<(), AlreadyInstalled> {
    INSTALLED
      .set(destination)
      .map_err(|_installed| AlreadyInstalled)
  }
}

#[cfg(all(feature = "std", target_has_atomic = "ptr"))]
#[must_use = "this effect does nothing until it is run"]
pub fn install<LoggingService: Destinations>(
  destination: &'static LogDestination,
) -> impl Effect<(), AlreadyInstalled, LoggingService> {
  move |logging: &mut LoggingService| logging.install(destination)
}

#[cfg(feature = "std")]
const DEFAULT: Option<&LogDestination> = Some(&LogDestination {
  minimum: Severity::Warning,
  write: |record| {
    let Ok(()) = stderr(record);
  },
});

#[cfg(not(feature = "std"))]
const DEFAULT: Option<&LogDestination> = None;

#[cfg(feature = "std")]
fn stderr(record: Record<'_>) -> Result<(), Never> {
  use std::io::Write;

  match writeln!(std::io::stderr().lock(), "{record}") {
    Ok(()) => Ok(()),
    Err(_stderr_cannot_deliver_the_diagnostic) => Ok(()),
  }
}

#[doc(hidden)]
#[must_use = "this effect does nothing until it is run"]
pub fn destination_for<LoggingService: Destinations>(
  severity: Severity,
) -> impl Effect<Option<&'static LogDestination>, Never, LoggingService> {
  move |logging: &mut LoggingService| logging.selected(severity)
}

#[doc(hidden)]
#[must_use = "this effect does nothing until it is run"]
pub fn emit<'destination>(
  record: Record<'_>,
) -> impl Effect<(), Never, &'destination LogDestination> {
  move |destination: &mut &'destination LogDestination| {
    #[cfg(feature = "std")]
    match record.severity {
      Severity::Error => {
        let Ok(()) = orbit::keep_error(record.module, record.message);
      }
      Severity::Trace | Severity::Debug | Severity::Info | Severity::Warning => {}
    }

    (destination.write)(record);

    Ok(())
  }
}

#[macro_export]
#[doc(hidden)]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one expansion captures the caller's module and evaluates formatting arguments only after the destination accepts the severity"
  )
)]
macro_rules! report {
  ($severity:ident, $($message:tt)+) => {{
    let severity = $crate::Severity::$severity;
    let Ok(selected) = $crate::LocalLogging::run($crate::destination_for(severity));
    match selected {
      Some(destination) => {
        let Ok(()) = $crate::run_shared($crate::emit($crate::Record {
          severity,
          module: ::core::module_path!(),
          message: ::core::format_args!($($message)+),
        }), destination);
      }
      None => {},
    }
  }};
}

#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "supplies Trace severity while preserving the caller's module and deferred formatting"
  )
)]
macro_rules! trace {
  ($($message:tt)+) => { $crate::report!(Trace, $($message)+) };
}

#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "supplies Debug severity while preserving the caller's module and deferred formatting"
  )
)]
macro_rules! debug {
  ($($message:tt)+) => { $crate::report!(Debug, $($message)+) };
}

#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "supplies Info severity while preserving the caller's module and deferred formatting"
  )
)]
macro_rules! info {
  ($($message:tt)+) => { $crate::report!(Info, $($message)+) };
}

#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "supplies Warning severity while preserving the caller's module and deferred formatting"
  )
)]
macro_rules! warn {
  ($($message:tt)+) => { $crate::report!(Warning, $($message)+) };
}

#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "supplies Error severity while preserving the caller's module and deferred formatting"
  )
)]
macro_rules! error {
  ($($message:tt)+) => { $crate::report!(Error, $($message)+) };
}

#[cfg(all(test, target_has_atomic = "ptr"))]
mod tests {
  use super::*;
  use core::cell::Cell;
  use std::string::ToString;

  std::thread_local! {
    static RECEIVED: Cell<bool> = const { Cell::new(false) };
  }

  static DESTINATION: LogDestination = LogDestination {
    minimum: Severity::Warning,
    write: |record| {
      assert_eq!(record.severity, Severity::Warning);
      assert_eq!(record.module, module_path!());
      assert_eq!(record.message.to_string(), "diagnostic 42");
      RECEIVED.set(true);
    },
  };

  #[test]
  fn a_supplied_destination_receives_diagnostics_at_its_threshold() {
    let Ok(()) = run_shared(
      LogDestination::record(Record {
        severity: Severity::Info,
        module: module_path!(),
        message: format_args!("below the threshold"),
      }),
      &DESTINATION,
    );
    assert!(!RECEIVED.get());

    let Ok(()) = run_shared(
      LogDestination::record(Record {
        severity: Severity::Warning,
        module: module_path!(),
        message: format_args!("diagnostic {}", 42),
      }),
      &DESTINATION,
    );
    assert!(RECEIVED.get());
  }

  #[cfg(feature = "std")]
  #[test]
  fn a_host_installs_its_destination_once() {
    let Ok(verbose) = LocalLogging::run(destination_for(Severity::Info));
    let Ok(warnings) = LocalLogging::run(destination_for(Severity::Warning));
    assert!(verbose.is_none());
    assert_eq!(warnings.is_some(), cfg!(feature = "std"));

    assert_eq!(LocalLogging::run(install(&DESTINATION)), Ok(()));
    assert_eq!(
      LocalLogging::run(install(&DESTINATION)),
      Err(AlreadyInstalled)
    );

    let evaluated = Cell::new(false);
    debug!("{:?}", evaluated.set(true));
    assert!(!evaluated.get());

    warn!("diagnostic {}", 42);
    assert!(RECEIVED.get());
  }
}
