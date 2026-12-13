//! The native milestone's single-document publication store. The supervisor
//! owns it so both a published document and its receipt outlive the service.
//! Assigning the whole record is the publication point on the scheduler CPU.

#![forbid(unsafe_code)]

use console_core_computer_concepts::Equality;
use console_core_never::Never;

pub const RECORD_BYTES: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationIdentifier(u64);

impl OperationIdentifier {
  pub fn from_wire(value: u64) -> Result<Option<Self>, Never> {
    Ok(match value {
      0 => None,
      1.. => Some(Self(value)),
    })
  }

  pub fn wire_number(self) -> Result<u64, Never> {
    Ok(self.0)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Document {
  pub operation: OperationIdentifier,
  pub bytes: [u8; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
  Published,
  Recovered,
  Conflict,
}

pub const REVISION: u64 = 1;

#[derive(Default)]
pub struct Store {
  published: Option<Document>,
}

impl Store {
  pub fn recover(record: [u8; 16]) -> Result<Self, Never> {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = record;
    let Ok(identifier) =
      OperationIdentifier::from_wire(u64::from_le_bytes([a, b, c, d, e, f, g, h]));
    Ok(Self {
      published: identifier.map(|operation| Document {
        operation,
        bytes: [i, j, k, l, m, n, o, p],
      }),
    })
  }

  pub fn record(&self) -> Result<[u8; 16], Never> {
    Ok(match self.published {
      None => [0; 16],
      Some(document) => {
        let Ok(operation) = document.operation.wire_number();
        let [a, b, c, d, e, f, g, h] = operation.to_le_bytes();
        let [i, j, k, l, m, n, o, p] = document.bytes;
        [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]
      }
    })
  }

  pub fn commit(&mut self, request: Document) -> Result<Commit, Never> {
    Ok(match self.published {
      None => {
        self.published = Some(request);
        Commit::Published
      }
      Some(published) => match Equality::from(request == published) {
        Equality::Equal => Commit::Recovered,
        Equality::Unequal => Commit::Conflict,
      },
    })
  }

  pub fn published(&self) -> Result<Option<Document>, Never> {
    Ok(self.published)
  }
}
