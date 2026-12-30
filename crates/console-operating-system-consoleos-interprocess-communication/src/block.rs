//! One bounded block exchange on a supervisor-assigned volume endpoint.
//! The endpoint owner authenticates the process, checks the live generation
//! and admits fresh numbers. Its reserved slot owns every byte through
//! completion or safe withdrawal. These checks allocate nothing and perform
//! no I/O. They cannot establish authority or settle a slot on their own.

pub mod driver;

use crate::RequestIdentifier;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use core::cmp::Ordering;

pub const SECTOR_BYTES: u32 = 512;
pub type Sector = [u8; 512];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Volume {
  pub generation: u64,
  pub sectors: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tag {
  pub generation: u64,
  pub request: RequestIdentifier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Invalid {
  Generation,
  RequestNumber,
  OutOfRange,
  Length,
  Operation,
}

impl Tag {
  fn check(self) -> Result<(), Invalid> {
    match (self.generation, self.request) {
      (0, _) => Err(Invalid::Generation),
      (1.., RequestIdentifier(0)) => Err(Invalid::RequestNumber),
      (1.., RequestIdentifier(1..)) => Ok(()),
    }
  }
}

#[doc = "Every address is a sector index relative to the granted volume."]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
  Read(u64),
  Write(u64),
  Flush,
}

impl Operation {
  fn check_range(self, blocks: u64) -> Result<(), Invalid> {
    match (self, blocks) {
      (Self::Flush, 0) => Err(Invalid::OutOfRange),
      (Self::Flush, 1..) => Ok(()),
      (Self::Read(index) | Self::Write(index), _) => match index.cmp(&blocks) {
        Ordering::Less => Ok(()),
        Ordering::Equal | Ordering::Greater => Err(Invalid::OutOfRange),
      },
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
  tag: Tag,
  operation: Operation,
  payload: Option<Sector>,
}

impl Request {
  #[doc = "Copy one complete write sector. Reads and flushes carry no caller bytes."]
  pub fn new(tag: Tag, operation: Operation, bytes: &[u8], blocks: u64) -> Result<Self, Invalid> {
    tag.check()?;
    operation.check_range(blocks)?;
    let payload = match (operation, bytes) {
      (Operation::Write(_), supplied) => {
        let sector = Sector::try_from(supplied).map_err(|_| Invalid::Length)?;
        Some(sector)
      }
      (Operation::Read(_) | Operation::Flush, []) => None,
      (Operation::Read(_) | Operation::Flush, [_, ..]) => return Err(Invalid::Length),
    };
    Ok(Self {
      tag,
      operation,
      payload,
    })
  }

  pub fn tag(&self) -> Result<Tag, Never> {
    Ok(self.tag)
  }

  pub fn operation(&self) -> Result<Operation, Never> {
    Ok(self.operation)
  }

  pub fn payload(&self) -> Result<Option<&Sector>, Never> {
    Ok(self.payload.as_ref())
  }

  #[doc = "The receiver supplies its own live grant before translating an address."]
  pub fn check_volume(&self, volume: Volume) -> Result<(), Invalid> {
    match Equality::from(self.tag.generation == volume.generation) {
      Equality::Equal => self.operation.check_range(volume.sectors),
      Equality::Unequal => Err(Invalid::Generation),
    }
  }

  #[doc = "Match even a failure against the exact pending operation and address."]
  pub fn validate(&self, reply: &Reply) -> Result<Completion, Invalid> {
    match (
      Equality::from(self.tag.generation == reply.tag.generation),
      Equality::from(self.tag.request == reply.tag.request),
      Equality::from(self.operation == reply.operation),
    ) {
      (Equality::Unequal, _, _) => Err(Invalid::Generation),
      (Equality::Equal, Equality::Unequal, _) => Err(Invalid::RequestNumber),
      (Equality::Equal, Equality::Equal, Equality::Unequal) => Err(Invalid::Operation),
      (Equality::Equal, Equality::Equal, Equality::Equal) => Ok(reply.completion),
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
  Refused,
  Unavailable,
  Io,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Completion {
  Read(Sector),
  #[doc = "The transfer completed. Durability requires a successful flush."]
  Written,
  #[doc = "The device confirmed durability of the preceding writes."]
  Flushed,
  Failed(Failure),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reply {
  tag: Tag,
  operation: Operation,
  completion: Completion,
}

impl Reply {
  pub fn new(tag: Tag, operation: Operation, completion: Completion) -> Result<Self, Invalid> {
    tag.check()?;

    match (operation, &completion) {
      (Operation::Read(_), Completion::Read(_))
      | (Operation::Write(_), Completion::Written)
      | (Operation::Flush, Completion::Flushed)
      | (_, Completion::Failed(_)) => Ok(Self {
        tag,
        operation,
        completion,
      }),
      (Operation::Read(_), Completion::Written | Completion::Flushed)
      | (Operation::Write(_), Completion::Read(_) | Completion::Flushed)
      | (Operation::Flush, Completion::Read(_) | Completion::Written) => Err(Invalid::Operation),
    }
  }

  pub fn tag(&self) -> Result<Tag, Never> {
    Ok(self.tag)
  }

  pub fn operation(&self) -> Result<Operation, Never> {
    Ok(self.operation)
  }
}

#[cfg(test)]
mod tests;
