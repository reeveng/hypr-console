//! Capability table adapter for a single bounded request window.

use console_core_computer_concepts::Equality;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::document_store::OperationIdentifier;
use console_kernel::handles::{ChannelHandle, DirectPacket, HandleError, Kernel, PacketRoute};
use console_operating_system_consoleos::interprocess_communication::{
  Call, Effect, Event, Packet, QueueCleanup, Receipt, RequestIdentifier, Slot, State,
};

use super::Error;

pub(super) enum ReplyTarget {
  Waiting(ChannelHandle),
  Deferred(ChannelHandle),
}

pub(super) enum Delivery {
  Queued,
  Direct,
}

pub(super) enum Receive {
  Arrived(Packet),
  Wait,
  Closed,
}

pub(super) struct Channel {
  state: State,
}

impl Channel {
  pub(super) const EMPTY: Self = Self {
    state: State::EMPTY,
  };

  #[cfg(feature = "native-session")]
  pub(super) fn review(
    &self,
    packet: Packet,
  ) -> Result<
    console_operating_system_consoleos::interprocess_communication::storage::Submission,
    console_core_never::Never,
  > {
    self.state.storage_request(packet)
  }

  pub(super) fn submit(
    &mut self,
    kernel: &mut Kernel,
    client: ChannelHandle,
    packet: Packet,
    waiting: Option<ChannelHandle>,
  ) -> Result<Option<Delivery>, Error> {
    let Ok(next) = Call::handle(self.state, Event::Submit(packet));

    match next.effect {
      Some(Effect::Reserved) => {}
      None => return Ok(None),
      Some(Effect::Received | Effect::Refunded { .. } | Effect::Claimed(_)) => {
        return Err(Error::Transport);
      }
    }

    let path = admit_submission(kernel, client, waiting)?;

    self.deliver_submission(kernel, (client, packet), next, path)
  }

  fn deliver_submission(
    &mut self,
    kernel: &mut Kernel,
    (client, packet): (ChannelHandle, Packet),
    next: console_core_state_machine::SingleTransition<State, Effect>,
    path: DirectPacket,
  ) -> Result<Option<Delivery>, Error> {
    match path {
      DirectPacket::Admitted => {
        let Ok(delivered) = Call::handle(next.state, Event::Receive(packet));

        match delivered.effect {
          Some(Effect::Received) => {
            self.state = delivered.state;
            Ok(Some(Delivery::Direct))
          }
          None | Some(Effect::Reserved | Effect::Refunded { .. } | Effect::Claimed(_)) => {
            Err(Error::Transport)
          }
        }
      }
      DirectPacket::QueueRequired => {
        write(kernel, client, packet)?;
        self.state = next.state;

        Ok(Some(Delivery::Queued))
      }
    }
  }

  pub(super) fn receive(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
  ) -> Result<Receive, Error> {
    let receive = read(kernel, server)?;
    self.claim_request(receive)
  }

  fn claim_request(&mut self, receive: Receive) -> Result<Receive, Error> {
    let packet = match receive {
      Receive::Arrived(packet) => packet,
      Receive::Wait => return Ok(Receive::Wait),
      Receive::Closed => return Ok(Receive::Closed),
    };
    let Ok(next) = Call::handle(self.state, Event::Receive(packet));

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

  pub(super) fn reply(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
    target: ReplyTarget,
    reply: Packet,
  ) -> Result<Option<(Effect, Delivery)>, Error> {
    let Ok(next) = Call::handle(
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
    let delivery = deliver(kernel, server, target, reply)?;
    self.state = next.state;
    Ok(Some((effect, delivery)))
  }

  pub(super) fn end(
    &mut self,
    kernel: &mut Kernel,
    server: ChannelHandle,
    event: Event,
  ) -> Result<Option<Effect>, Error> {
    let Ok(next) = Call::handle(self.state, event);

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

    Ok(next.effect)
  }

  pub(super) fn take(&mut self, identifier: RequestIdentifier) -> Result<Option<Receipt>, Error> {
    let Ok(next) = Call::handle(self.state, Event::Take(identifier));
    self.state = next.state;

    match next.effect {
      Some(Effect::Claimed(outcome)) => Ok(Some(outcome)),
      None => Ok(None),
      Some(Effect::Reserved | Effect::Received | Effect::Refunded { .. }) => {
        Err(Error::Transport)
      }
    }
  }

  pub(super) fn slot(&self) -> Result<Slot, console_core_never::Never> {
    self.state.slot()
  }

  pub(super) fn reserved(&self) -> Result<u8, console_core_never::Never> {
    self.state.reserved()
  }
}

fn admit_submission(
  kernel: &mut Kernel,
  client: ChannelHandle,
  waiting: Option<ChannelHandle>,
) -> Result<DirectPacket, Error> {
  match waiting {
    Some(server) => kernel
      .admit_direct_packet(PacketRoute {
        writer: client,
        reader: server,
      })
      .map_err(Error::Handle),
    None => Ok(DirectPacket::QueueRequired),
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

fn deliver(
  kernel: &mut Kernel,
  server: ChannelHandle,
  target: ReplyTarget,
  reply: Packet,
) -> Result<Delivery, Error> {
  let client = match target {
    ReplyTarget::Waiting(client) => {
      let route = PacketRoute {
        writer: server,
        reader: client,
      };
      return deliver_waiting(kernel, route, reply);
    }
    ReplyTarget::Deferred(client) => client,
  };
  transfer_packet(kernel, server, reply, client)?;
  Ok(Delivery::Queued)
}

fn deliver_waiting(
  kernel: &mut Kernel,
  route: PacketRoute,
  reply: Packet,
) -> Result<Delivery, Error> {
  let server = route.writer;
  let client = route.reader;
  let admission = kernel.admit_direct_packet(route)?;

  match admission {
    DirectPacket::Admitted => Ok(Delivery::Direct),
    DirectPacket::QueueRequired => {
      transfer_packet(kernel, server, reply, client)?;
      Ok(Delivery::Queued)
    }
  }
}
