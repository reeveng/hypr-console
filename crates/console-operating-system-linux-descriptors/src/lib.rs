//! Linux shared memory, descriptor transfer and readiness registrations.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io;

pub mod memory;
#[cfg(feature = "packets")]
pub mod packets;
pub mod registrations;

pub fn restrict_process_dumps() -> io::Result<()> {
  use rustix::process::{DumpableBehavior, set_dumpable_behavior};
  set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
  Ok(())
}
