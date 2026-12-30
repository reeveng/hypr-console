//! ConsoleOS maps scheduled calls and document approvals onto kernel channels.

#![no_std]
#![forbid(unsafe_code)]

pub use console_kernel::interprocess_communication::*;

pub mod block;
pub mod document_store;
pub mod storage;
pub mod system_call;

#[cfg(kani)]
#[path = "../proofs/publication.rs"]
mod proofs;
