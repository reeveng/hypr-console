//! Direct calls across replacement of a service. The supervisor owns one
//! route per client. The kernel supplies process identities and endpoints.
//! Call retains request numbers and receipts across endpoint replacement.

use super::{Call, Effect, Event, Packet, Receipt, RequestIdentifier, State};
use crate::handles::{
  ChannelHandle, DirectPacket, HandleError, HandleValue, Kernel, PacketRoute, ProcessId,
};
use console_core_state_machine::{Never, SingleEffectMachine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
  server: ProcessId,
  client: ProcessId,
  endpoint: HandleValue,
  request: RequestIdentifier,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
  Revoked,
  Offline,
  Busy,
  Stale,
  Transport(HandleError),
}

impl From<HandleError> for Failure {
  fn from(error: HandleError) -> Self {
    Self::Transport(error)
  }
}

struct Link {
  client: ChannelHandle,
  server: ChannelHandle,
}

enum Binding {
  Detached(Option<ProcessId>),
  Connected(Link),
  Revoked,
}

pub struct Route {
  owner: ProcessId,
  binding: Binding,
  call: State,
}

impl Route {
  pub fn new(owner: ProcessId) -> Result<Self, Never> {
    Ok(Self {
      owner,
      binding: Binding::Detached(None),
      call: State::EMPTY,
    })
  }

  #[doc = "Install fresh endpoints after the supervisor retires the previous process. Process IDs increase within one kernel boot. The kernel checks the actual pair on every delivery."]
  pub fn bind(
    &mut self,
    instance: ProcessId,
    grant: impl FnOnce() -> Result<(ChannelHandle, ChannelHandle), Failure>,
  ) -> Result<ChannelHandle, Failure> {
    self.bind_with(instance, &mut (), move |()| grant())
  }

  pub fn bind_with<Context>(
    &mut self,
    instance: ProcessId,
    context: &mut Context,
    grant: impl FnOnce(&mut Context) -> Result<(ChannelHandle, ChannelHandle), Failure>,
  ) -> Result<ChannelHandle, Failure> {
    self.authorize(instance)?;
    let (client, server) = grant(context)?;
    ((&client.process, &server.process) == (&self.owner, &instance))
      .then_some(())
      .ok_or(Failure::Stale)?;
    self.binding = Binding::Connected(Link { client, server });
    Ok(client)
  }

  fn authorize(&self, instance: ProcessId) -> Result<(), Failure> {
    (instance != self.owner)
      .then_some(())
      .ok_or(Failure::Stale)?;

    match self.binding {
      Binding::Revoked => Err(Failure::Revoked),
      Binding::Connected(_) => Err(Failure::Busy),
      Binding::Detached(Some(previous)) => {
        (instance > previous).then_some(()).ok_or(Failure::Stale)
      }
      Binding::Detached(None) => Ok(()),
    }
  }

  fn link(&self) -> Result<&Link, Failure> {
    match &self.binding {
      Binding::Connected(link) => Ok(link),
      Binding::Revoked => Err(Failure::Revoked),
      Binding::Detached(_) => Err(Failure::Offline),
    }
  }

  #[doc = "Called with the authenticated sender. The server receives the packet in this same serialized turn. No credit is spent if direct delivery fails."]
  pub fn submit(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    packet: Packet,
  ) -> Result<Ticket, Failure> {
    let link = self.link()?;
    (caller == self.owner).then_some(()).ok_or(Failure::Stale)?;
    let Ok(sent) = Call::handle(self.call, Event::Submit(packet));
    let Ok(received) = Call::handle(sent.state, Event::Receive(packet));

    match (sent.effect, received.effect) {
      (Some(Effect::Reserved), Some(Effect::Received)) => {}
      _ => return Err(Failure::Busy),
    }

    admit(kernel, link.client, link.server)?;
    let ticket = Ticket {
      server: link.server.process,
      client: caller,
      endpoint: link.server.handle,
      request: packet.identifier,
    };
    self.call = received.state;
    Ok(ticket)
  }

  pub fn reply(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    ticket: Ticket,
    value: u64,
  ) -> Result<Receipt, Failure> {
    let link = self.link()?;
    ((link.server.process, caller, self.owner, link.server.handle)
      == (caller, ticket.server, ticket.client, ticket.endpoint))
      .then_some(())
      .ok_or(Failure::Stale)?;
    let Ok(next) = Call::handle(
      self.call,
      Event::Reply {
        identifier: ticket.request,
        value,
      },
    );

    match next.effect {
      Some(Effect::Refunded { receipt, .. }) => {
        admit(kernel, link.server, link.client)?;
        self.call = next.state;
        Ok(receipt)
      }
      None | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_)) => {
        Err(Failure::Stale)
      }
    }
  }

  #[doc = "Settle before replacing the link. The supervisor closes both endpoints. A late exit cannot take down a replacement."]
  pub fn detach(&mut self, server: ProcessId) -> Result<Option<Receipt>, Failure> {
    let link = self.link()?;
    (link.server.process == server)
      .then_some(())
      .ok_or(Failure::Stale)?;
    self.binding = Binding::Detached(Some(server));
    let Ok(next) = Call::handle(self.call, Event::ServerExit);
    self.call = next.state;
    let Ok(receipt) = refund(next.effect);
    Ok(receipt)
  }

  #[doc = "Withdraw future delivery permanently. Already earned terminal receipts remain claimable once."]
  pub fn revoke(&mut self) -> Result<Option<Receipt>, Never> {
    self.binding = Binding::Revoked;
    let Ok(next) = Call::handle(self.call, Event::ServerExit);
    self.call = next.state;
    refund(next.effect)
  }

  pub fn take(
    &mut self,
    caller: ProcessId,
    request: RequestIdentifier,
  ) -> Result<Option<Receipt>, Failure> {
    (caller == self.owner).then_some(()).ok_or(Failure::Stale)?;
    let Ok(next) = Call::handle(self.call, Event::Take(request));
    self.call = next.state;
    Ok(match next.effect {
      Some(Effect::Claimed(receipt)) => Some(receipt),
      None | Some(Effect::Reserved | Effect::Received | Effect::Refunded { .. }) => None,
    })
  }
}

fn refund(effect: Option<Effect>) -> Result<Option<Receipt>, Never> {
  Ok(match effect {
    Some(Effect::Refunded { receipt, .. }) => Some(receipt),
    None | Some(Effect::Reserved | Effect::Received | Effect::Claimed(_)) => None,
  })
}

fn admit(
  kernel: &mut Kernel,
  writer: ChannelHandle,
  reader: ChannelHandle,
) -> Result<(), Failure> {
  let delivery = kernel.admit_direct_packet(PacketRoute { writer, reader })?;

  match delivery {
    DirectPacket::Admitted => Ok(()),
    DirectPacket::QueueRequired => Err(Failure::Busy),
  }
}
