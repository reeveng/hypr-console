//! The queue owns a durable job. Workers receive only the grants for an
//! isolated attempt. Replacing a worker retires its ability to complete
//! the job. Only the destination receives the publication grant.

use console_core_arithmetic::checked_in;
use console_core_state_machine_contract::identity::{Device, Generation, Grant, Operation};
use console_core_state_machine_contract::{EffectDependencies, Never, Service};
use console_core_state_machine_handoff::handoff::{Plan, Source};
use console_core_state_machine_sequence::sequence::{Next, Stage};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Attempt {
  pub worker: Device,
  pub generation: Generation,
  pub inputs: Grant,
  pub budget: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Assignment {
  pub attempt: Attempt,
  pub publication: Operation,
  pub destination: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Failure {
  Denied,
  Expired,
  Exhausted,
  InvalidOutput,
  Unavailable,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Reply {
  Verified(Grant),
  Reassigned(Attempt),
  Withdrawn,
  Failed(Failure),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Publication {
  pub operation: Operation,
  pub destination: Grant,
  pub output: Grant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Outcome {
  Publish(Publication),
  Withdrawn,
  Failed(Failure),
}

impl EffectDependencies for Assignment {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::WorkQueue])
  }
}

impl Stage for Assignment {
  type Reply = Reply;
  type Output = Outcome;

  fn advance(self, reply: Reply) -> Result<Next<Self, Outcome>, Never> {
    let outcome = match reply {
      Reply::Verified(output) => Outcome::Publish(Publication {
        operation: self.publication,
        destination: self.destination,
        output,
      }),
      Reply::Reassigned(attempt) => return self.replace(attempt),
      Reply::Withdrawn => Outcome::Withdrawn,
      Reply::Failed(fault) => Outcome::Failed(fault),
    };

    Ok(Next::Finish(outcome))
  }
}

impl Assignment {
  fn replace(self, attempt: Attempt) -> Result<Next<Self, Outcome>, Never> {
    let current = self.attempt.generation.0;
    let replacement = attempt.generation.0;

    match checked_in(current, ..replacement) {
      Ok(_) => Ok(Next::Run(Self { attempt, ..self })),
      Err(_expired) => Ok(Next::Finish(Outcome::Failed(Failure::Expired))),
    }
  }
}

impl Plan for Publication {
  type Error = Failure;
  const SERVICES: &'static [Service] = &[Service::WorkQueue];

  fn after_commit(&self) -> Result<Source, Never> {
    Ok(Source::Keep)
  }
}
