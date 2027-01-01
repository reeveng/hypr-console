//! Select the host provider for atomic writes.
#![forbid(unsafe_code)]

pub use console_operating_system_atomic_write_contracts::*;

#[cfg(unix)]
pub use console_operating_system_unix_atomic_writes::*;
