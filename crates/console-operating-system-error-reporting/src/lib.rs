//! Queue severe reports on hosts with an Orbit outbox.

pub enum ReportLevel {
  Error,
  Fatal,
}

cfg_select! {
  target_os = "linux" => {
    mod orbit;
    pub use orbit::keep;

    pub mod outbox {
      pub const OUTBOX_SUPPORTED: bool = true;
      pub use super::orbit::{Destination, LocalOrbit, OrbitServices, Outbox};
    }
  }
  _ => {
    pub mod outbox {
      pub const OUTBOX_SUPPORTED: bool = false;
    }

    use console_core_never::Never;
    use std::fmt;

    pub fn keep(
      _level: ReportLevel,
      _module: &str,
      _message: fmt::Arguments<'_>,
      _warn: impl Fn(fmt::Arguments<'_>) -> Result<(), Never>,
    ) -> Result<(), Never> {
      Ok(())
    }
  }
}
