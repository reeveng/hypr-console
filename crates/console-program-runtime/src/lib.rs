//! Platform-independent program and command execution.
//!
//! Use [`configuration`] to bind a configuration file to an application
//! machine. This module is available on freestanding targets.
//!
//! A platform supplies time, arrivals, effects and command operations.
//! The execution loop owns initialization, queued replies, timer subscriptions
//! and stopping rules. Simulation runs the same loop.
//!
//! Implement [`Platform`] for arrivals and effects, [`Clock`] for elapsed time,
//! and [`commands::Platform`] for command operations. [`execute_with`] accepts
//! a [`TransitionExecutor`] for decisions. The driver commits each request
//! before running the returned work. [`Seeded`] selects between two executors
//! with a reproducible sequence.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod background_job;
pub mod commands;
pub use console_program_contract::configuration;
pub mod execution;
pub mod installation;
mod jobs;
mod placement;
pub mod simulation;

pub use console_core_effect::portable::Effect;

pub use execution::{
  Clock, Completed, ExecutionError, Inline, Limit, Platform, Services, TransitionExecutor, Wake,
  execute, execute_with,
};
pub use jobs::{Invocation, ReplyStatus};
pub use placement::{PlacementError, Seeded};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subscribed {
  Yes,
  No,
}
