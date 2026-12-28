//! A caller-supplied executor for workers that live across multiple operations.
//!
//! [`Workers::start`] starts work independently of the caller. A job can wait
//! for a later submission from the caller, so it must be able to run after
//! `start` returns. An error means the executor discarded the job before
//! starting it.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use core::error::Error;
use core::fmt;
use core::num::NonZeroU32;

use console_core_never::Never;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
  Finished,
  Pending,
}

impl From<bool> for WorkerState {
  fn from(finished: bool) -> Self {
    match finished {
      true => Self::Finished,
      false => Self::Pending,
    }
  }
}

trait Completion: Send + Sync {
  fn state(&self) -> Result<WorkerState, Never>;

  fn join(self: Box<Self>) -> Result<(), Failed>;
}

struct Work<Handle, Join> {
  handle: Handle,
  state: fn(&Handle) -> Result<WorkerState, Never>,
  join: Join,
}

impl<Handle, Join> Completion for Work<Handle, Join>
where
  Handle: Send + Sync,
  Join: FnOnce(Handle) -> Result<(), Failed> + Send + Sync,
{
  fn state(&self) -> Result<WorkerState, Never> {
    (self.state)(&self.handle)
  }

  fn join(self: Box<Self>) -> Result<(), Failed> {
    (self.join)(self.handle)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkerInstance {}

pub type WorkerId = console_core_universally_unique_identifiers::Uuid<WorkerInstance>;

pub struct Worker {
  id: WorkerId,
  completion: Box<dyn Completion>,
}

impl Worker {
  pub fn id(&self) -> Result<WorkerId, Never> {
    Ok(self.id)
  }

  pub fn new(
    id: WorkerId,
    join: impl FnOnce() -> Result<(), Failed> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    Self::with_completion(id, (), |_| Ok(WorkerState::Pending), move |()| join())
  }

  pub fn with_completion<Handle: Send + Sync + 'static>(
    id: WorkerId,
    handle: Handle,
    state: fn(&Handle) -> Result<WorkerState, Never>,
    join: impl FnOnce(Handle) -> Result<(), Failed> + Send + Sync + 'static,
  ) -> Result<Self, Never> {
    Ok(Self {
      id,
      completion: Box::new(Work {
        handle,
        state,
        join,
      }),
    })
  }

  #[doc = "Report whether the provider can confirm that work has ended."]
  pub fn state(&self) -> Result<WorkerState, Never> {
    self.completion.state()
  }

  pub fn join(self) -> Result<(), Failed> {
    self.completion.join()
  }
}

pub trait Workers {
  type StartError: Error;

  fn parallelism(&self) -> Result<NonZeroU32, Never>;

  fn start(
    &self,
    name: String,
    work: impl FnOnce() + Send + 'static,
  ) -> Result<Worker, Self::StartError>;

  fn join(&self, worker: Worker) -> Result<(), Failed> {
    worker.join()
  }
}

pub struct Serial;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndependentWorkUnavailable;

impl fmt::Display for IndependentWorkUnavailable {
  fn fmt(&self, into: &mut fmt::Formatter<'_>) -> fmt::Result {
    into.write_str("this executor cannot start an independent worker")
  }
}

impl Error for IndependentWorkUnavailable {}

impl Workers for Serial {
  type StartError = IndependentWorkUnavailable;

  fn parallelism(&self) -> Result<NonZeroU32, Never> {
    Ok(NonZeroU32::MIN)
  }

  fn start(
    &self,
    _name: String,
    _work: impl FnOnce() + Send + 'static,
  ) -> Result<Worker, Self::StartError> {
    Err(IndependentWorkUnavailable)
  }
}
