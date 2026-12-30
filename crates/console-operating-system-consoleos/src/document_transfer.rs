//! One opt-in export to the session's dedicated local echo endpoint.
//!
//! The trusted session owner calls [Transfer::approve] with a fresh caller-local
//! grant and the retained receipt after explicit consent. [Transfer::confirm]
//! reopens the authoritative slot. Only the exact document, including its
//! operation identity, can move to [Transfer::send_confirmed]. Storage can
//! be released between those steps. [Transfer::send] composes both effects.
//!
//! The owner serializes the calls with cancellation and revocation. A failed
//! exchange may already have reached the peer, so it never authorizes a retry.
//! No receipt, grant, or device authority is sent to the network provider.

use crate::interprocess_communication::document_store::{
  OperationIdentifier, Recovery, Store, reopen,
};
use crate::publication::Record;
use console_core_effect::channel_schema::Schema;
use console_core_state_machine::{identity::Grant, portable::Effect};
use console_program_contract::services::document_transfer;
pub use document_transfer::Failure;

type Revision = document_transfer::Document<OperationIdentifier, [u8; 8]>;

#[doc = "One bounded exchange with the preselected echo peer. The provider owns"]
#[doc = "the endpoint and deadline. Refusal or timeout must never trigger a resend."]
pub trait Network {
  fn echo(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Failure>;
}

struct Endpoint<'a, P>(&'a mut P);

impl<P: Network> document_transfer::Network<[u8; 8]> for Endpoint<'_, P> {
  fn echo(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Failure> {
    self.0.echo(bytes)
  }
}

struct Slot<'a, P>(&'a mut P);

impl<P: Recovery> document_transfer::Recovery<OperationIdentifier, [u8; 8]> for Slot<'_, P> {
  fn reopen(&mut self) -> Result<Revision, Failure> {
    let store = reopen().run(self.0).map_err(|_| Failure::Storage)?;
    revision(store, Failure::Mismatch)
  }
}

fn revision(store: Store, absent: Failure) -> Result<Revision, Failure> {
  let Ok(published) = store.published();
  let document = published.ok_or(absent)?;
  Ok(Revision {
    revision: document.operation,
    payload: document.bytes,
  })
}

pub struct Transfer(document_transfer::Transfer<Grant, OperationIdentifier, [u8; 8]>);

impl Transfer {
  #[doc = "Only the trusted owner chooses the grant and receipt after opt-in."]
  pub fn approve(grant: Grant, confirmed: [u8; 16]) -> Result<Self, Failure> {
    match grant {
      Grant(0) => return Err(Failure::Denied),
      Grant(1..) => {}
    }

    let store = Record
      .decode_effect(&confirmed)
      .run(&mut ())
      .map_err(|_| Failure::InvalidReceipt)?;
    let document = revision(store, Failure::InvalidReceipt)?;
    let Ok(approved) = document_transfer::Transfer::approve(grant, document);
    Ok(Self(approved))
  }

  pub fn cancel(&mut self, grant: Grant) -> Result<(), Failure> {
    self.0.cancel(grant)
  }

  pub fn revoke(&mut self, grant: Grant) -> Result<(), Failure> {
    self.0.revoke(grant)
  }

  #[must_use = "reopen the authorized slot and retain the confirmed document"]
  pub fn confirm<P: Recovery>(&mut self, grant: Grant) -> impl Effect<(), Failure, P> {
    move |volume: &mut P| self.0.confirm(grant).run(&mut Slot(volume))
  }

  #[must_use = "consume the confirmed approval for one bounded local echo"]
  pub fn send_confirmed<P: Network>(&mut self, grant: Grant) -> impl Effect<[u8; 8], Failure, P> {
    move |network: &mut P| self.0.send_confirmed(grant).run(&mut Endpoint(network))
  }

  #[must_use = "confirm against storage and send only the reopened bytes"]
  pub fn send<R: Recovery, P: Network>(
    &mut self,
    grant: Grant,
    volume: &mut R,
  ) -> impl Effect<[u8; 8], Failure, P> {
    move |network: &mut P| {
      self
        .0
        .send(grant, &mut Slot(volume))
        .run(&mut Endpoint(network))
    }
  }
}

#[cfg(test)]
mod tests;
