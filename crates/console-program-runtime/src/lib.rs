//! Platform-independent program and command execution.
//!
//! Use [`configuration`] to bind a configuration file to an application
//! machine. This module is available on freestanding targets.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
  feature = "programs",
  doc = r#"

The `programs` feature provides the event loop and command adapter.
The default `std` feature enables the hosted filesystem path effects.
A platform supplies time, arrivals, effects and command operations. The
execution loop owns initialization, queued replies, timer subscriptions and
stopping rules. Run the effect returned by [`execute`] with the chosen platform.
Simulation runs the same loop.

Implement [`Platform`] for arrivals and effects, [`Clock`] for elapsed time,
and [`commands::Platform`] for command operations. The command adapter chooses
the representation of its executables.

[`execute_with`] accepts a [`TransitionExecutor`] for a program's decisions.
The loop sends one request at a time and commits the resulting effects in
order. Executors can choose where to run a transition while the platform
continues to own effect execution and arrivals.
Use [`Seeded`] to choose between two executors with a reproducible sequence.
"#
)]

#[cfg(feature = "programs")]
extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(feature = "background-jobs")]
pub mod background_job;
#[cfg(feature = "programs")]
pub mod commands;
pub use console_program_contract::configuration;
#[cfg(feature = "programs")]
pub mod execution;
pub mod installation;
#[cfg(feature = "programs")]
mod jobs;
#[cfg(feature = "programs")]
mod placement;
#[cfg(feature = "programs")]
pub mod simulation;

pub use console_core_effect::portable::Effect;

#[cfg(feature = "programs")]
pub use execution::{
  Clock, Completed, ExecutionError, Inline, Limit, Platform, Services, TransitionExecutor, Wake,
  execute, execute_with,
};
#[cfg(feature = "programs")]
pub use jobs::{Invocation, ReplyStatus};
#[cfg(feature = "programs")]
pub use placement::{PlacementError, Seeded};

#[cfg(feature = "programs")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subscribed {
  Yes,
  No,
}
