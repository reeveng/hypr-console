//! Fixed-size slot encoding. The document store owns the receipt format.
//! Only a validated selector and body may be confirmed as one revision.

pub use super::format::Image;
use super::format::{self, payload};
use super::{Damaged, Document, Store, VACANT};
use crate::interprocess_communication::block;
use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

#[doc = "Canonical receipt shared by the retained copy and the durable body."]
#[doc = "Only sixteen zero bytes denote an empty slot. The store owns the wire layout."]
pub struct Record;

impl Schema for Record {
  type Value = Store;
  type Encoded = [u8; 16];
  type Requirements = ();
  type Error = Damaged;
  type Description = &'static str;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok("ConsoleOS document receipt")
  }

  #[doc = "Store already requires a nonzero operation in every occupied slot."]
  fn check(&self, _: &Store) -> Result<(), Damaged> {
    Ok(())
  }

  fn read(&self, bytes: &[u8; 16], _: &mut ()) -> Result<Store, Damaged> {
    let Ok(store) = Store::recover(*bytes);
    let Ok(canonical) = store.record();
    let Ok(relation) = Identity::<[u8; 16]>::SCHEMA.equivalent(&canonical, bytes);

    match relation {
      Equivalence::Equal => Ok(store),
      Equivalence::Different => Err(Damaged),
    }
  }

  fn write(&self, store: &Store, _: &mut ()) -> Result<[u8; 16], Damaged> {
    let Ok(bytes) = store.record();
    Ok(bytes)
  }
}

impl Image {
  pub(super) fn pair(document: Document) -> Result<(Self, Self), Never> {
    let mut store = Store::default();
    let Ok(_first) = store.commit(document);
    let Ok(record) = store.record();
    Self::for_receipt(record)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Selector {
  Vacant,
  Selected(Result<[u8; 8], Damaged>),
}

impl Selector {
  pub(super) fn read(bytes: &block::Sector) -> Result<Self, Never> {
    let Ok(relation) = Identity::<block::Sector>::SCHEMA.equivalent(bytes, &VACANT);
    Ok(match relation {
      Equivalence::Equal => Self::Vacant,
      Equivalence::Different => Self::Selected(payload(bytes)),
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Body([u8; 16]);

impl Body {
  pub(super) fn read(bytes: &block::Sector) -> Result<Self, Damaged> {
    let record = payload(bytes)?;
    Ok(Self(record))
  }

  pub(super) fn selected(self, checksum: Result<[u8; 8], Damaged>) -> Result<Document, Damaged> {
    let selected = checksum?;
    let store = Record.decode_effect(&self.0).run(&mut ())?;
    let Ok(published) = store.published();
    let document = published.ok_or(Damaged)?;
    let Ok(actual) = format::checksum(&self.0);
    let Ok(relation) = Identity::<[u8; 8]>::SCHEMA.equivalent(&actual, &selected);

    match relation {
      Equivalence::Equal => Ok(document),
      Equivalence::Different => Err(Damaged),
    }
  }
}
