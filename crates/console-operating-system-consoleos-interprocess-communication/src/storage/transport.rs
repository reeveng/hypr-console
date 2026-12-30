//! One supervisor-owned document route. A fresh client endpoint identifies
//! each incarnation. Commands carry values only. Admission and delivery share
//! one serialized turn, with at most one packet or receipt per direction.
//! The dispatcher supplies authenticated endpoints and retires their handles.
//! A stalled peer must be cancelled or retired by the dispatcher's deadline.

use super::{Access, Binding, Denied, Dispatch, Submission};
use crate::{
  Effect, Event, OperationIdentifier, Packet, QueueCleanup, Receipt, RequestIdentifier, Slot,
};
use console_core_computer_concepts::Equality;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::handles::{ChannelHandle, DirectPacket, HandleError, Kernel, PacketRoute};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
  Handle(HandleError),
  Transport,
}

impl From<HandleError> for Error {
  fn from(error: HandleError) -> Self {
    Self::Handle(error)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
  Connected,
  ServerExited,
  ClientExited,
}

pub enum ReplyTarget {
  Waiting(ChannelHandle),
  Deferred(ChannelHandle),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
  Queued,
  Direct,
}

pub enum Receive {
  Arrived(Packet),
  Wait,
  Closed,
}

pub struct Channel {
  state: super::Channel,
  client: ChannelHandle,
  server: ChannelHandle,
  phase: Phase,
}

fn same(expected: ChannelHandle, caller: ChannelHandle) -> Result<(), Error> {
  ((expected.process, expected.handle) == (caller.process, caller.handle))
    .then_some(())
    .ok_or(Error::Transport)
}

fn admit(kernel: &mut Kernel, writer: ChannelHandle, reader: ChannelHandle) -> Result<(), Error> {
  let decision = kernel.admit_direct_packet(PacketRoute { writer, reader })?;

  match decision {
    DirectPacket::Admitted => Ok(()),
    DirectPacket::QueueRequired => Err(Error::Handle(HandleError::ChannelFull)),
  }
}

#[doc = "Propose a single call transition. Only the transport may commit it after checking both peers and any queue write."]
pub(crate) fn prepare(
  state: super::Channel,
  dispatch: Dispatch,
  preferred: Delivery,
) -> Result<Option<(super::Channel, Delivery)>, Error> {
  let Ok(next) = state.submit(dispatch);

  match next.effect {
    Some(Effect::Reserved) => {}
    None => return Ok(None),
    Some(Effect::Received | Effect::Refunded { .. } | Effect::Claimed(_)) => {
      return Err(Error::Transport);
    }
  }

  match (preferred, dispatch) {
    (Delivery::Queued, _)
    | (
      Delivery::Direct,
      Dispatch::Approved(super::Request {
        access: Access::Read,
        ..
      }),
    ) => Ok(Some((next.state, Delivery::Queued))),
    (Delivery::Direct, _) => {
      let Ok(packet) = dispatch.packet();
      let Ok(delivered) = super::Channel::handle(next.state, Event::Receive(packet));
      (delivered.effect == Some(Effect::Received))
        .then_some(Some((delivered.state, Delivery::Direct)))
        .ok_or(Error::Transport)
    }
  }
}

impl Channel {
  pub fn open(
    kernel: &mut Kernel,
    client: ChannelHandle,
    server: ChannelHandle,
  ) -> Result<Self, Error> {
    (client.process != server.process)
      .then_some(())
      .ok_or(Error::Transport)?;
    admit(kernel, client, server)?;
    admit(kernel, server, client)?;
    let Ok(state) = super::Channel::new(Binding::Client {
      process: client.process,
      channel: client.handle,
    });
    Ok(Self {
      state,
      client,
      server,
      phase: Phase::Connected,
    })
  }

  #[doc = "Install a fresh pair only after server exit. Preserve the receipt and retired request numbers."]
  pub fn replace(
    &mut self,
    kernel: &mut Kernel,
    client: ChannelHandle,
    server: ChannelHandle,
  ) -> Result<(), Error> {
    (self.phase == Phase::ServerExited
      && client.process == self.client.process
      && client.handle > self.client.handle
      && server.process > self.server.process)
      .then_some(())
      .ok_or(Error::Transport)?;
    let mut next = Self::open(kernel, client, server)?;
    next.state.call = self.state.call;
    *self = next;
    Ok(())
  }

  fn connected(&self) -> Result<(), Error> {
    (self.phase == Phase::Connected)
      .then_some(())
      .ok_or(Error::Transport)
  }

  pub fn review(&self, packet: Packet) -> Result<Submission, console_core_never::Never> {
    match self.phase {
      Phase::Connected => self.state.review(packet),
      Phase::ServerExited | Phase::ClientExited => Ok(Submission::Invalid),
    }
  }

  #[doc = "Authenticate the receiver and recheck the sending capability immediately before consuming the one-use approval."]
  pub fn claim(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
    access: Access,
  ) -> Result<(), Denied> {
    self.connected().map_err(|_| Denied)?;
    same(self.server, server).map_err(|_| Denied)?;
    kernel
      .check_packet_route(PacketRoute {
        writer: self.client,
        reader: server,
      })
      .map_err(|_| Denied)?;
    self.state.claim(access)
  }

  pub fn revoke(&mut self, packet: Packet) -> Result<(), Denied> {
    self.state.revoke(packet)
  }

  pub fn submit(
    &mut self,
    kernel: &mut Kernel,
    client: ChannelHandle,
    dispatch: Dispatch,
    waiting: Option<ChannelHandle>,
  ) -> Result<Option<Delivery>, Error> {
    self.connected()?;
    same(self.client, client)?;
    let preferred = match waiting {
      Some(reader) => {
        same(self.server, reader)?;
        Delivery::Direct
      }
      None => Delivery::Queued,
    };
    let proposal = prepare(self.state, dispatch, preferred)?;
    let (state, delivery) = match proposal {
      Some(accepted) => accepted,
      None => return Ok(None),
    };
    admit(kernel, client, self.server)?;

    match delivery {
      Delivery::Queued => {
        let Ok(packet) = dispatch.packet();
        write(kernel, client, packet)?;
      }
      Delivery::Direct => {}
    }

    self.state = state;
    Ok(Some(delivery))
  }

  pub fn receive(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
  ) -> Result<Receive, Error> {
    same(self.server, server)?;

    match self.phase {
      Phase::ServerExited => return Err(Error::Transport),
      Phase::ClientExited => return Ok(Receive::Closed),
      Phase::Connected => {}
    }

    let Ok(slot) = self.state.slot();

    match slot {
      Slot::Queued(_) => {}
      Slot::Free | Slot::Received(_) | Slot::Ready(_) => return Ok(Receive::Wait),
    }

    let receive = read(kernel, server)?;
    self.claim_request(receive)
  }

  fn claim_request(&mut self, receive: Receive) -> Result<Receive, Error> {
    let packet = match receive {
      Receive::Arrived(packet) => packet,
      Receive::Wait => return Ok(Receive::Wait),
      Receive::Closed => return Ok(Receive::Closed),
    };
    let Ok(next) = super::Channel::handle(self.state, Event::Receive(packet));

    match next.effect {
      Some(Effect::Received) => {
        self.state = next.state;
        Ok(Receive::Arrived(packet))
      }
      None | Some(Effect::Reserved | Effect::Refunded { .. } | Effect::Claimed(_)) => {
        Err(Error::Transport)
      }
    }
  }

  pub fn reply(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
    target: ReplyTarget,
    reply: Packet,
  ) -> Result<Option<(Effect, Delivery)>, Error> {
    same(self.server, server)?;
    let Ok(slot) = self.state.slot();

    match slot {
      Slot::Received(request)
        if request.identifier == reply.identifier && request.operation == reply.operation => {}
      Slot::Free | Slot::Queued(_) | Slot::Received(_) | Slot::Ready(_) => return Ok(None),
    }

    self.connected()?;
    let Ok(next) = super::Channel::handle(
      self.state,
      Event::Reply {
        identifier: reply.identifier,
        value: reply.value,
      },
    );
    let effect = match next.effect {
      Some(effect) => effect,
      None => return Ok(None),
    };
    let client = match target {
      ReplyTarget::Waiting(client) | ReplyTarget::Deferred(client) => client,
    };
    same(self.client, client)?;
    admit(kernel, server, client)?;
    let delivery = match target {
      ReplyTarget::Waiting(_) => Delivery::Direct,
      ReplyTarget::Deferred(_) => {
        transfer_packet(kernel, server, reply, client)?;
        Delivery::Queued
      }
    };
    self.state = next.state;
    Ok(Some((effect, delivery)))
  }

  pub fn end(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
    event: Event,
  ) -> Result<Option<Effect>, Error> {
    same(self.server, server)?;
    let phase = match (event, self.phase) {
      (Event::ClientExit, _) => Phase::ClientExited,
      (Event::ServerExit, Phase::ClientExited) => Phase::ClientExited,
      (Event::ServerExit, _) => Phase::ServerExited,
      (Event::Cancel(_), Phase::Connected) => Phase::Connected,
      _ => return Err(Error::Transport),
    };
    let Ok(next) = super::Channel::handle(self.state, event);

    match next.effect {
      Some(Effect::Refunded {
        receipt,
        cleanup: QueueCleanup::DiscardRequest,
      }) => {
        check_packet(read(kernel, server), receipt.packet)?;
      }
      Some(Effect::Refunded {
        cleanup: QueueCleanup::None,
        ..
      })
      | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_))
      | None => {}
    }

    self.state = next.state;
    self.phase = phase;

    Ok(next.effect)
  }

  pub fn take(&mut self, identifier: RequestIdentifier) -> Result<Option<Receipt>, Error> {
    let Ok(next) = super::Channel::handle(self.state, Event::Take(identifier));
    self.state = next.state;

    match next.effect {
      Some(Effect::Claimed(outcome)) => Ok(Some(outcome)),
      None => Ok(None),
      Some(Effect::Reserved | Effect::Received | Effect::Refunded { .. }) => {
        Err(Error::Transport)
      }
    }
  }

  pub fn slot(&self) -> Result<Slot, console_core_never::Never> {
    self.state.slot()
  }

  pub fn reserved(&self) -> Result<u8, console_core_never::Never> {
    self.state.reserved()
  }
}

fn transfer_packet(
  kernel: &mut Kernel,
  server: ChannelHandle,
  reply: Packet,
  client: ChannelHandle,
) -> Result<(), Error> {
  write(kernel, server, reply)?;
  check_packet(read(kernel, client), reply)?;
  Ok(())
}

fn check_packet(receive: Result<Receive, Error>, expected: Packet) -> Result<(), Error> {
  let arrived = receive?;

  match arrived {
    Receive::Arrived(packet) => match Equality::from(packet == expected) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Error::Transport),
    },
    Receive::Wait | Receive::Closed => Err(Error::Transport),
  }
}

fn write(kernel: &mut Kernel, endpoint: ChannelHandle, packet: Packet) -> Result<(), Error> {
  let operation = match packet.operation {
    Some(operation) => {
      let Ok(number) = operation.wire_number();
      number
    }
    None => 0,
  };
  let words = [
    packet.identifier.0.to_le_bytes(),
    operation.to_le_bytes(),
    packet.value.to_le_bytes(),
  ];
  kernel.write(endpoint.process, endpoint.handle, words.as_flattened(), &[])?;

  Ok(())
}

fn read(kernel: &mut Kernel, endpoint: ChannelHandle) -> Result<Receive, Error> {
  let message = match kernel.read_packet(endpoint.process, endpoint.handle) {
    Ok(message) => message,
    Err(HandleError::ShouldWait) => return Ok(Receive::Wait),
    Err(HandleError::PeerClosed) => return Ok(Receive::Closed),
    Err(error) => return Err(Error::Handle(error)),
  };
  decode_packet(message)
}

fn decode_packet(message: [u8; 24]) -> Result<Receive, Error> {
  let (identifier, operation_bytes, value) = match message.as_chunks::<8>() {
    ([identifier, operation, value], []) => (identifier, operation, value),
    _ => return Err(Error::Transport),
  };

  let Ok(operation) = OperationIdentifier::from_wire(u64::from_le_bytes(*operation_bytes));
  Ok(Receive::Arrived(Packet {
    identifier: RequestIdentifier(u64::from_le_bytes(*identifier)),
    operation,
    value: u64::from_le_bytes(*value),
  }))
}
