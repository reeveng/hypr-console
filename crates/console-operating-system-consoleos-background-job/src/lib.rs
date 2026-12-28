//! Retain one named job and its terminal status independently of the requesting context.

#![no_std]
#![forbid(unsafe_code)]

use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_program_contract::background_job::{Id, Name, Outcome, Status};
use console_program_contract::services::kernel::Fault;

pub struct Job {
  pub name: Name,
  status: Status,
}

impl Job {
  #[doc = "The queue owner supplies a newly reserved identifier for each admitted run."]
  pub fn start(name: Name, id: Id) -> Result<Self, Never> {
    Ok(Self {
      name,
      status: Status::Running(Some(id)),
    })
  }

  pub fn status(&self) -> Result<Status, Never> {
    Ok(self.status)
  }

  pub fn settle(&mut self, run: Id, outcome: Outcome) -> Result<(), Fault> {
    match Equality::from(self.status == Status::Running(Some(run))) {
      Equality::Equal => {
        self.status = Status::Finished { id: run, outcome };
        Ok(())
      }
      Equality::Unequal => Err(Fault::Stale),
    }
  }
}
