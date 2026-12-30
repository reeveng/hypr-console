//! Native mechanisms for authority, accounting, scheduling and isolation.
//! Applications and services interpret content and choose their policies.
//! See the kernel security laws in os_design.md.

#![no_std]

extern crate alloc;

pub mod identifiers {
  pub use console_core_universally_unique_identifiers::*;
}

pub mod amd_vi_tables;
pub mod compute;
pub mod events;
pub mod frame_mappings;

pub mod handles {
  pub use console_kernel_handles::*;
}

#[cfg(feature = "paravirtual-devices")]
pub mod paravirtual_devices {
  pub use console_kernel_paravirtual_devices::*;
}

pub mod heap;
pub mod hibernation;
pub mod interprocess_communication;
pub mod interrupts;
pub mod locking;
pub mod memory;
pub mod scheduling;
pub mod screen;
pub mod usb_keyboard;
pub mod user_buffers;

#[cfg(any(test, kani))]
#[path = "../proofs/revocation_budget.rs"]
mod revocation_budget;

#[cfg(kani)]
#[path = "../proofs/fusion.rs"]
mod fusion;

#[cfg(kani)]
#[path = "../proofs/protocols.rs"]
mod protocols;

pub use console_kernel_handles::ByteCount;
