//! Platform-independent program and command execution.
//!
//! Use [`configuration`] to bind a configuration file to an application
//! machine. This module is available on freestanding targets.

#![cfg_attr(not(feature = "programs"), no_std)]
#![cfg_attr(
  feature = "programs",
  doc = r#"

The default `programs` feature provides the event loop and command adapter.
A platform supplies time, arrivals, effects and command operations. The
execution loop owns initialization, queued replies, timer subscriptions and
stopping rules. Use [`provide`] to bind a platform before running the program.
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

#[cfg(feature = "background-jobs")]
pub mod background_job;
#[cfg(feature = "programs")]
pub mod commands;
pub mod configuration;
#[cfg(feature = "programs")]
pub mod execution;
pub mod installation;
#[cfg(feature = "programs")]
mod jobs;
#[cfg(feature = "programs")]
mod placement;
#[cfg(feature = "programs")]
pub mod simulation;

#[cfg(feature = "programs")]
pub use execution::{
  Clock, Completed, ExecutionError, Inline, Limit, Platform, Provided, TransitionExecutor, Wake,
  execute, execute_with, provide,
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
