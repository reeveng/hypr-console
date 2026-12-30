//! Local services for hosted applications and services.
//! Portable machines depend on their capability contracts directly.

#![forbid(unsafe_code)]

pub mod identifiers {
  pub use console_core_randomness::{
    Identifiers, SharedRegistry, SystemRandomness, reserve_identifier,
  };
  pub use console_core_universally_unique_identifiers::*;
}

pub use console_operating_system_hosted::*;
