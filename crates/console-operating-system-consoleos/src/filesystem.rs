//! Supervised direct calls to a versioned volume. The supervisor owns the route
//! and endpoints and supplies the authenticated process and current permits.
//! Only the client borrow reaches application code. Each call retains one
//! kernel credit while the provider runs. The typed arguments live in the
//! dispatcher for that synchronous turn. No addresses travel in the packet.
//! The caller bounds device waits and releases both handles on teardown.
//!
//! The request number belongs to the channel. The save operation belongs to
//! the editor and survives reconnects. A lost reply requires reconciliation.

use crate::{
  files::versioned::{
    self, Error, Permit, Volume,
    watch::{Poll, Subscription},
  },
  interprocess_communication::{Outcome, Packet, Receipt, RequestIdentifier, supervised},
};
use console_core_effect::{
  filesystem::{Classify, File, PlatformError, SystemError},
  portable::Effect,
};
use console_core_state_machine::{
  Never,
  identity::{Grant, Operation, User},
};
use console_kernel::handles::{ChannelHandle, Kernel, ProcessId};
use console_program_contract::save::Event;
use console_program_contract::services::storage::BlockDevice;

pub mod boot;
mod client;
pub mod folders;
pub mod migration;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
  Storage(Error),
  Admission(supervised::Failure),
  RequestExhausted,
  LostReply(supervised::Failure),
  MismatchedReply,
}

impl From<Error> for Failure {
  fn from(error: Error) -> Self {
    Self::Storage(error)
  }
}

impl versioned::SaveFailure for Failure {
  fn settle(self, operation: Operation) -> Result<Event, Self> {
    match self {
      Self::Storage(error) => error.settle(operation).map_err(Self::Storage),
      Self::LostReply(_) | Self::MismatchedReply => Ok(Event::Lost(operation)),
      Self::Admission(_) | Self::RequestExhausted => Err(self),
    }
  }
}

impl Classify for Failure {
  fn classify(&self) -> Result<SystemError, Never> {
    Ok(match self {
      Self::Storage(error) => return error.classify(),
      Self::Admission(reason) => match reason {
        supervised::Failure::Revoked => SystemError::PermissionDenied,
        supervised::Failure::Offline => SystemError::NotConnected,
        supervised::Failure::Busy => SystemError::Busy,
        supervised::Failure::Stale => SystemError::Stale,
        supervised::Failure::Transport(_) => SystemError::BadResource,
      },
      Self::RequestExhausted => SystemError::Exhausted,
      Self::LostReply(_) => SystemError::Closed,
      Self::MismatchedReply => SystemError::InvalidData,
    })
  }
}

pub struct Connection {
  route: supervised::Route,
  server: ProcessId,
  user: User,
  last: u64,
}

impl Connection {
  #[doc = "The supervisor binds the authenticated user to an existing channel pair."]
  pub fn bind(user: User, client: ChannelHandle, server: ChannelHandle) -> Result<Self, Failure> {
    let Ok(mut route) = supervised::Route::new(client.process);
    let _endpoint = route
      .bind(server.process, || Ok((client, server)))
      .map_err(Failure::Admission)?;
    Ok(Self {
      route,
      server: server.process,
      user,
      last: 0,
    })
  }

  pub fn revoke(&mut self) -> Result<(), Never> {
    let Ok(_settled) = self.route.revoke();
    Ok(())
  }

  #[doc = "Keep ownership of the typed reply until the client claims its receipt."]
  fn deliver<T, Provider>(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    provider: &mut Provider,
    work: impl Effect<T, Error, Provider>,
  ) -> Result<T, Failure> {
    let next = self.last.checked_add(1).ok_or(Failure::RequestExhausted)?;
    let identifier = RequestIdentifier(next);
    let packet = Packet {
      identifier,
      operation: None,
      value: next,
    };
    let ticket = self
      .route
      .submit(kernel, caller, packet)
      .map_err(Failure::Admission)?;
    self.last = next;
    let response = work.run(provider);
    self.confirm_reply(kernel, caller, ticket, packet)?;
    response.map_err(Failure::Storage)
  }

  fn confirm_reply(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    ticket: supervised::Ticket,
    packet: Packet,
  ) -> Result<(), Failure> {
    match self.route.reply(kernel, self.server, ticket, packet.value) {
      Ok(_) => {}
      Err(error) => {
        let Ok(()) = self.revoke();
        let _settled = self
          .route
          .take(caller, packet.identifier)
          .map_err(Failure::LostReply)?;
        return Err(Failure::LostReply(error));
      }
    }

    let receipt = self
      .route
      .take(caller, packet.identifier)
      .map_err(Failure::LostReply)?;
    let expected = Receipt {
      packet,
      outcome: Outcome::Reply(packet.value),
    };
    (receipt == Some(expected))
      .then_some(())
      .ok_or(Failure::MismatchedReply)
  }
}

pub struct Service<D> {
  volume: Volume<D>,
}

impl<D: BlockDevice> Service<D> {
  pub fn new(volume: Volume<D>) -> Result<Self, Never> {
    Ok(Self { volume })
  }

  pub fn root(&self) -> Result<File, Error> {
    self.volume.root()
  }

  #[doc = "Only the trusted dispatcher can bind storage, kernel and user grants."]
  pub fn client<'turn>(
    &'turn mut self,
    connection: &'turn mut Connection,
    kernel: &'turn mut Kernel,
    caller: ProcessId,
    permits: &'turn [Permit],
  ) -> Result<Client<'turn, D>, Failure> {
    let files = self.volume.client(connection.user, permits)?;
    Ok(Client {
      connection,
      kernel,
      caller,
      permits,
      files,
    })
  }

  pub fn into_volume(self) -> Result<Volume<D>, Never> {
    Ok(self.volume)
  }
}

pub struct Client<'turn, D> {
  connection: &'turn mut Connection,
  kernel: &'turn mut Kernel,
  caller: ProcessId,
  permits: &'turn [Permit],
  files: versioned::Client<'turn, D>,
}

impl<'turn, D: BlockDevice> Client<'turn, D> {
  fn send<T>(
    &mut self,
    work: impl Effect<T, Error, versioned::Client<'turn, D>>,
  ) -> Result<T, Failure> {
    self
      .connection
      .deliver(self.kernel, self.caller, &mut self.files, work)
  }
}

#[must_use = "run to obtain a cursor at the last confirmed change"]
pub fn subscribe<'turn, D: BlockDevice>(
  grant: Grant,
  file: File,
) -> impl Effect<Subscription, PlatformError<Failure>, Client<'turn, D>> {
  move |client: &mut Client<'turn, D>| {
    client
      .send(|files: &mut versioned::Client<'turn, D>| files.subscribe(grant, file))
      .map_err(|error| PlatformError::from(("FileSystem", "subscribe", error)))
  }
}

#[must_use = "run to read one change and recheck authority"]
pub fn poll<'turn, D: BlockDevice>(
  cursor: Subscription,
) -> impl Effect<Poll, PlatformError<Failure>, Client<'turn, D>> {
  move |client: &mut Client<'turn, D>| {
    client
      .send(|files: &mut versioned::Client<'turn, D>| files.poll(cursor))
      .map_err(|error| PlatformError::from(("FileSystem", "poll", error)))
  }
}
