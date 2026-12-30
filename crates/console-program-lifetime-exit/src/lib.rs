//! The outcome published after a scope finishes cleanup.

#![no_std]
#![forbid(unsafe_code)]

pub use console_program_lifetime_cause::{Cause, Defect};

#[derive(Debug)]
pub enum Exit<A, E> {
  Success(A),
  Failure(Cause<E>),
}
