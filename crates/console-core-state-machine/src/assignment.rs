//! The queue owns a durable job. Workers receive only the grants for an
//! isolated attempt. Replacing a worker retires its ability to complete
//! the job. Only the destination receives the publication grant.

use core::cmp::Ordering;
use crate::handoff::{Plan, Source};
use crate::identity::{Device, Generation, Grant, Operation};
use crate::sequence::{Next, Stage};
use crate::{EffectDependencies, Never, Service};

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
    Ok(match attempt.generation.0.cmp(&self.attempt.generation.0) {
      Ordering::Greater => Next::Run(Self { attempt, ..self }),
      Ordering::Less | Ordering::Equal => Next::Finish(Outcome::Failed(Failure::Expired)),
    })
  }
}

impl Plan for Publication {
  type Error = Failure;
  const SERVICES: &'static [Service] = &[Service::WorkQueue];

  fn after_commit(&self) -> Result<Source, Never> {
    Ok(Source::Keep)
  }
}
