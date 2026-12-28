//! The native milestone's single-document publication store. The supervisor
//! owns it so both a published document and its receipt outlive the service.
//! In memory the supervisor assigns the whole record at once. On disk it
//! acknowledges a publication only after the provider confirms durability.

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

#[doc = "Exclusive access to one durable publication slot. The provider owns the grant and serializes access for the entire effect. Reopening must validate the record and confirm durability, even after an interrupted flush. Missing, damaged and unavailable storage are different from a fresh slot."]
pub trait Publication {
  type Error;

  fn reopen(&mut self) -> Result<Option<Document>, Self::Error>;

  #[doc = "Publish the body and its operation together. Return success only after both are durable. An error can also mean the acknowledgement was lost."]
  fn persist(&mut self, document: Document) -> Result<(), Self::Error>;
}

#[must_use = "run against the publication slot to validate its durable contents"]
pub fn reopen<P: Publication>()
-> impl console_core_state_machine::portable::Effect<Store, P::Error, P> {
  |provider: &mut P| {
    let published = provider.reopen()?;
    Ok(Store { published })
  }
}

#[doc = "Every attempt starts by observing the owner. A retry cannot reissue a write from an outdated in-memory view after an ambiguous failure."]
#[must_use = "run against the publication slot that owns this operation"]
pub fn publish<P: Publication>(
  document: Document,
) -> impl console_core_state_machine::portable::Effect<Commit, P::Error, P> {
  use console_core_state_machine::portable::Effect;

  move |provider: &mut P| {
    let mut store = reopen().run(provider)?;
    let Ok(result) = store.commit(document);

    match result {
      Commit::Published => provider.persist(document)?,
      Commit::Recovered | Commit::Conflict => {}
    }

    Ok(result)
  }
}
