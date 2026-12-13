//! Shared lifetime policy for detached work and requests to stop running work.
//!
//! A detached child belongs to whoever asked to run it. It can be waited for
//! or reaped after it ends. Dropping the handle leaves it running. Dropping
//! a detached thread handle likewise leaves the thread running.
//!
//! A process bound to its parent's lifetime needs help from the host. The
//! platform adapter supplies process-tree cleanup and interruption by identity.

#![cfg_attr(not(any(feature = "host", test)), no_std)]

extern crate alloc;

pub mod layer;
#[cfg(feature = "host")]
mod process;
mod resource;
pub mod supervision;
#[cfg(feature = "host")]
pub mod threads;
#[cfg(feature = "host")]
pub mod wait;

#[cfg(feature = "host")]
pub use console_core_processes::{capture_output, wait_for_exit};
pub use console_core_state_machine::portable::Effect;
#[cfg(feature = "host")]
pub use process::*;
pub use resource::{Cause, Defect, Exit, Resource, acquire_release};
