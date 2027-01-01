//! One supervised filesystem-to-driver route. Each call delivers a fixed
//! header and at most one copied sector. The reservation spans driver turns.
//! The caller lends no memory to the driver. Its DMA and retirement policy
//! remain with the device owner. Only a successful flush confirms durability.
//!
//! The supervisor supplies authenticated process identities and fresh
//! endpoints. It retains ownership of the handles and their teardown. A
//! transport error after dispatch can mean that the device already wrote
//! the data. Reopen the authoritative publication before retrying.

use crate::interprocess_communication::{
  Packet, Receipt, RequestIdentifier,
  block::{self, Completion, Invalid, Operation, Reply, Request, Sector, Tag},
  supervised::{Failure, Route, Ticket},
};
use crate::publication::Damaged;
use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_kernel::handles::{ChannelHandle, Kernel, ProcessId};
use console_program_contract::services::storage::{
  Block, BlockDevice, BlockReading, BlockSynchronization, BlockWriting, flush, read_blocks,
  write_blocks,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
  Transport(Failure),
  Protocol(Invalid),
  Driver(block::Failure),
  Device(E),
  Damaged,
}

impl<E> From<Damaged> for Error<E> {
  fn from(_: Damaged) -> Self {
    Self::Damaged
  }
}

impl<E> From<Failure> for Error<E> {
  fn from(failure: Failure) -> Self {
    Self::Transport(failure)
  }
}

impl<E> From<Invalid> for Error<E> {
  fn from(invalid: Invalid) -> Self {
    Self::Protocol(invalid)
  }
}

pub struct Grant {
  pub client: ChannelHandle,
  pub driver: ChannelHandle,
  pub volume: block::Volume,
}

pub struct Channel {
  route: Route,
  grant: Grant,
  last: RequestIdentifier,
}

impl Channel {
  pub fn open(grant: Grant) -> Result<Self, Failure> {
    let Ok(mut route) = Route::new(grant.client.process);
    let _bound = route.bind(grant.driver.process, || Ok((grant.client, grant.driver)))?;
    Ok(Self {
      route,
      grant,
      last: RequestIdentifier(0),
    })
  }

  pub fn revoke(&mut self) -> Result<(), Never> {
    let Ok(_settled) = self.route.revoke();
    Ok(())
  }

  pub fn client<'a, P: Provider>(
    &'a mut self,
    kernel: &'a mut Kernel,
    caller: ProcessId,
    provider: P,
  ) -> Result<Client<'a, P>, Never> {
    Ok(Client {
      channel: self,
      kernel,
      caller,
      provider,
    })
  }

  #[doc = "Reserve one call and release the kernel borrow while the driver runs."]
  pub fn begin<E>(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    operation: Operation,
    bytes: &[u8],
  ) -> Result<Pending<'_>, Error<E>> {
    let request = self.prepare(operation, bytes)?;
    let ticket = self.send(kernel, caller, &request)?;
    Ok(Pending {
      channel: self,
      request,
      ticket,
    })
  }

  fn prepare(&self, operation: Operation, bytes: &[u8]) -> Result<Request, Invalid> {
    let next = self.last.0.checked_add(1).ok_or(Invalid::RequestNumber)?;
    let tag = Tag {
      generation: self.grant.volume.generation,
      request: RequestIdentifier(next),
    };
    Request::new(tag, operation, bytes, self.grant.volume.sectors)
  }

  fn send(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    request: &Request,
  ) -> Result<Ticket, Failure> {
    let Ok(tag) = request.tag();
    let Ok(payload) = request.payload();
    let size = match payload {
      Some(_) => block::SECTOR_BYTES,
      None => 0,
    };
    let packet = Packet {
      identifier: tag.request,
      value: tag.generation,
      operation: None,
    };
    let ticket = self
      .route
      .submit_with_payload(kernel, caller, packet, size)?;
    self.last = tag.request;
    Ok(ticket)
  }

  fn claim(&mut self, receipt: Receipt) -> Result<(), Failure> {
    let claimed = self.route.take(self.grant.client.process, self.last)?;

    let Ok(relation) = Identity::<Option<Receipt>>::SCHEMA.equivalent(&claimed, &Some(receipt));

    match relation {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(Failure::Stale),
    }
  }

  fn cancel(&mut self, ticket: Ticket) -> Result<(), Failure> {
    let cancelled = self.route.cancel(self.grant.client.process, ticket)?;
    self.claim(cancelled)
  }

  fn complete(
    &mut self,
    kernel: &mut Kernel,
    ticket: Ticket,
    outcome: &Completion,
  ) -> Result<(), Failure> {
    let size = match outcome {
      Completion::Read(_) => block::SECTOR_BYTES,
      Completion::Written | Completion::Flushed | Completion::Failed(_) => 0,
    };
    let delivery = self.route.reply_with_payload(
      kernel,
      self.grant.driver.process,
      ticket,
      self.grant.volume.generation,
      size,
    );

    match delivery {
      Ok(receipt) => self.claim(receipt),
      Err(fault) => {
        self.cancel(ticket)?;
        Err(fault)
      }
    }
  }
}

pub trait Provider {
  type Fault;

  fn exchange(&mut self, request: &Request) -> Result<Reply, Error<Self::Fault>>;
}

pub struct Device<'a, D> {
  pub disk: &'a mut D,
  pub volume: block::Volume,
}

impl<D: BlockDevice> Provider for Device<'_, D> {
  type Fault = <D as BlockReading>::Error;

  fn exchange(&mut self, request: &Request) -> Result<Reply, Error<Self::Fault>> {
    request.check_volume(self.volume)?;
    let Ok(tag) = request.tag();
    let Ok(operation) = request.operation();
    let completion = match operation {
      Operation::Read(at) => {
        let mut sector = [0; 512];
        read_blocks(Block(at), &mut sector)
          .run(self.disk)
          .map_err(Error::Device)?;
        Completion::Read(sector)
      }
      Operation::Write(at) => {
        let Ok(payload) = request.payload();
        let data = payload.ok_or(Invalid::Length)?;
        write_blocks(Block(at), data)
          .run(self.disk)
          .map_err(Error::Device)?;
        Completion::Written
      }
      Operation::Flush => {
        flush().run(self.disk).map_err(Error::Device)?;
        Completion::Flushed
      }
    };
    Reply::new(tag, operation, completion).map_err(Error::Protocol)
  }
}

pub struct Client<'a, P> {
  channel: &'a mut Channel,
  kernel: &'a mut Kernel,
  caller: ProcessId,
  provider: P,
}

impl<P: Provider> Client<'_, P> {
  fn transfer(
    &mut self,
    operation: Operation,
    bytes: &[u8],
  ) -> Result<Completion, Error<P::Fault>> {
    let pending = self
      .channel
      .begin(self.kernel, self.caller, operation, bytes)?;
    let Ok(request) = pending.request();
    let returned = self.provider.exchange(request);
    pending.finish(self.kernel, returned)
  }
}

#[must_use = "finish the driver call or revoke the channel before reuse"]
pub struct Pending<'a> {
  channel: &'a mut Channel,
  request: Request,
  ticket: Ticket,
}

impl Pending<'_> {
  pub fn request(&self) -> Result<&Request, Never> {
    Ok(&self.request)
  }

  pub fn finish<E>(
    self,
    kernel: &mut Kernel,
    result: Result<Reply, Error<E>>,
  ) -> Result<Completion, Error<E>> {
    let returned =
      result.and_then(|reply| self.request.validate(&reply).map_err(Error::Protocol));
    let ticket = self.ticket;

    match returned {
      Ok(completion) => {
        self.channel.complete(kernel, ticket, &completion)?;

        match completion {
          Completion::Failed(failure) => Err(Error::Driver(failure)),
          data @ (Completion::Read(_) | Completion::Written | Completion::Flushed) => Ok(data),
        }
      }
      Err(fault) => {
        self.channel.cancel(ticket)?;
        Err(fault)
      }
    }
  }
}

impl<P: Provider> BlockReading for Client<'_, P> {
  type Error = Error<P::Fault>;

  fn read_blocks(&mut self, start: Block, into: &mut [u8]) -> Result<(), Self::Error> {
    let sector = <&mut Sector>::try_from(into).map_err(|_| Invalid::Length)?;
    let completion = self.transfer(Operation::Read(start.0), &[])?;

    match completion {
      Completion::Read(data) => {
        *sector = data;
        Ok(())
      }
      Completion::Written | Completion::Flushed | Completion::Failed(_) => {
        Err(Error::Protocol(Invalid::Operation))
      }
    }
  }
}

impl<P: Provider> BlockWriting for Client<'_, P> {
  type Error = Error<P::Fault>;

  fn write_blocks(&mut self, start: Block, bytes: &[u8]) -> Result<(), Self::Error> {
    self.transfer(Operation::Write(start.0), bytes).map(|_| ())
  }
}

impl<P: Provider> BlockSynchronization for Client<'_, P> {
  type Error = Error<P::Fault>;

  fn flush(&mut self) -> Result<(), Self::Error> {
    self.transfer(Operation::Flush, &[]).map(|_| ())
  }
}
