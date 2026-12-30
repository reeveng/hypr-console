//! Direct calls across replacement of a service. The supervisor owns one
//! route per client and must give each binding a fresh endpoint pair.
//! The dispatcher supplies authenticated process identities and measures
//! payload bytes. Call retains request numbers and receipts across endpoint
//! replacement. A local cancellation releases the client's one call credit
//! without requiring a second delivery or rolling back server-side work.

mod binding;
use binding::{Binding, Link, Request, Work};

use super::{Call, Effect, Event, Packet, Receipt, RequestIdentifier, State};
use crate::handles::{
  ChannelHandle, DirectPacket, HandleError, HandleValue, Kernel, PacketRoute, ProcessId,
};
use console_core_state_machine::{Never, SingleEffectMachine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
  server: ProcessId,
  client: ProcessId,
  server_endpoint: HandleValue,
  client_endpoint: HandleValue,
  request: RequestIdentifier,
}

impl Ticket {
  fn issue(link: &Link, request: RequestIdentifier) -> Result<Self, Never> {
    Ok(Self {
      server: link.server.process,
      client: link.client.process,
      server_endpoint: link.server.handle,
      client_endpoint: link.client.handle,
      request,
    })
  }

  fn check_link(self, link: &Link) -> Result<(), Failure> {
    let Ok(bound) = Self::issue(link, self.request);

    (self == bound).then_some(()).ok_or(Failure::Stale)
  }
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

pub struct Route {
  binding: Binding,
  call: State,
}

impl Route {
  pub fn new(owner: ProcessId) -> Result<Self, Never> {
    let Ok(start) = Binding::initialize(&owner, None);
    Ok(Self {
      binding: start.state,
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
    let active = self.request_grant(instance)?;
    let result = grant(context);
    let Ok(finished) = self.binding.observe(Request::Granted(active, result));

    match finished {
      Some(Work::Connected(client)) => Ok(client),
      Some(Work::Refused(fault)) => Err(fault),
      None | Some(Work::Grant(_) | Work::Settle) => Err(Failure::Stale),
    }
  }

  fn request_grant(&mut self, instance: ProcessId) -> Result<ProcessId, Failure> {
    let Ok(work) = self.binding.observe(Request::Bind(instance));

    match work {
      Some(Work::Grant(active)) => Ok(active),
      Some(Work::Refused(fault)) => Err(fault),
      None | Some(Work::Connected(_) | Work::Settle) => Err(Failure::Stale),
    }
  }

  fn authorize_client(&self, caller: ProcessId) -> Result<(), Failure> {
    (caller == self.binding.owner)
      .then_some(())
      .ok_or(Failure::Stale)
  }

  #[doc = "Called with the authenticated sender. The server receives the packet in this same serialized turn. No credit is spent if direct delivery fails."]
  pub fn submit(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    packet: Packet,
  ) -> Result<Ticket, Failure> {
    self.submit_with_payload(kernel, caller, packet, 0)
  }

  #[doc = "The dispatcher measures the additional payload and completes delivery in this turn. Failed admission leaves both the request number and credit available for retry."]
  pub fn submit_with_payload(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    packet: Packet,
    bytes: u32,
  ) -> Result<Ticket, Failure> {
    let link = self.binding.link()?;
    self.authorize_client(caller)?;
    let Ok(sent) = Call::handle(self.call, Event::Submit(packet));
    let Ok(received) = Call::handle(sent.state, Event::Receive(packet));

    match (sent.effect, received.effect) {
      (Some(Effect::Reserved), Some(Effect::Received)) => {}
      _ => return Err(Failure::Busy),
    }

    let delivery = PacketRoute {
      writer: link.client,
      reader: link.server,
    };
    admit(kernel, delivery, bytes)?;
    self.call = received.state;
    let Ok(ticket) = Ticket::issue(link, packet.identifier);
    Ok(ticket)
  }

  #[doc = "The authenticated client can stop waiting on its own direct call. No packet is sent, so a failed transport cannot prevent the refund. Cancellation leaves one claimable receipt and does not undo work already performed by the server."]
  pub fn cancel(&mut self, caller: ProcessId, ticket: Ticket) -> Result<Receipt, Failure> {
    self.authorize_client(caller)?;
    let link = self.binding.link()?;
    ticket.check_link(link)?;
    let Ok(next) = Call::handle(self.call, Event::Cancel(ticket.request));
    let Ok(refunded) = refund(next.effect);
    let receipt = refunded.ok_or(Failure::Stale)?;
    self.call = next.state;
    Ok(receipt)
  }

  pub fn reply(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    ticket: Ticket,
    value: u64,
  ) -> Result<Receipt, Failure> {
    self.reply_with_payload(kernel, caller, ticket, value, 0)
  }

  #[doc = "Check the server's measured payload in the same serialized turn. The call stays pending if the reply cannot be delivered."]
  pub fn reply_with_payload(
    &mut self,
    kernel: &mut Kernel,
    caller: ProcessId,
    ticket: Ticket,
    value: u64,
    bytes: u32,
  ) -> Result<Receipt, Failure> {
    let link = self.binding.link()?;
    (caller == link.server.process)
      .then_some(())
      .ok_or(Failure::Stale)?;
    ticket.check_link(link)?;
    let Ok(next) = Call::handle(
      self.call,
      Event::Reply {
        identifier: ticket.request,
        value,
      },
    );

    match next.effect {
      Some(Effect::Refunded { receipt, .. }) => {
        let delivery = PacketRoute {
          writer: link.server,
          reader: link.client,
        };
        admit(kernel, delivery, bytes)?;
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
    let Ok(work) = self.binding.observe(Request::Detach(server));

    match work {
      Some(Work::Settle) => {
        let Ok(receipt) = self.settle();
        Ok(receipt)
      }
      Some(Work::Refused(fault)) => Err(fault),
      None | Some(Work::Grant(_) | Work::Connected(_)) => Err(Failure::Stale),
    }
  }

  #[doc = "Withdraw future delivery permanently. Already earned terminal receipts remain claimable once."]
  pub fn revoke(&mut self) -> Result<Option<Receipt>, Never> {
    let Ok(work) = self.binding.observe(Request::Revoke);

    match work {
      Some(Work::Settle) => self.settle(),
      None | Some(Work::Grant(_) | Work::Connected(_) | Work::Refused(_)) => Ok(None),
    }
  }

  fn settle(&mut self) -> Result<Option<Receipt>, Never> {
    let Ok(next) = Call::handle(self.call, Event::ServerExit);
    self.call = next.state;
    refund(next.effect)
  }

  pub fn take(
    &mut self,
    caller: ProcessId,
    request: RequestIdentifier,
  ) -> Result<Option<Receipt>, Failure> {
    self.authorize_client(caller)?;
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

fn admit(kernel: &mut Kernel, route: PacketRoute, bytes: u32) -> Result<(), Failure> {
  let delivery = kernel.admit_direct_packet_with_payload(route, bytes)?;

  match delivery {
    DirectPacket::Admitted => Ok(()),
    DirectPacket::QueueRequired => Err(Failure::Busy),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::handles::{Boot, ByteCount};
  use crate::interprocess_communication::Outcome;

  fn bound(boot: &mut Boot) -> Result<Route, Failure> {
    let server = boot.kernel.create_process(boot.root, boot.root_job)?;
    let handles = boot.kernel.handles(server.id)?;
    let handle = handles.first().copied().ok_or(Failure::Offline)?;
    let client = ChannelHandle {
      process: boot.root,
      handle: server.channel,
    };
    let endpoint = ChannelHandle {
      process: server.id,
      handle,
    };
    let Ok(mut route) = Route::new(boot.root);
    let _installed = route.bind(server.id, || Ok((client, endpoint)))?;

    Ok(route)
  }

  #[test]
  fn only_the_complete_ticket_releases_the_single_call_credit() -> Result<(), Failure> {
    let mut boot = Kernel::boot_with_memory_backing(ByteCount(65536), ByteCount(0), 0)?;
    let mut route = bound(&mut boot)?;
    let packet = Packet {
      identifier: RequestIdentifier(7),
      operation: None,
      value: 42,
    };
    let ticket = route.submit(&mut boot.kernel, boot.root, packet)?;
    let (client_endpoint, _) = boot.kernel.create_channel(ticket.client)?;
    let (server_endpoint, _) = boot.kernel.create_channel(ticket.server)?;
    let pending = route.call;
    assert_eq!(pending.reserved(), Ok(1));

    for wrong in [
      Ticket {
        client: ticket.server,
        ..ticket
      },
      Ticket {
        server: ticket.client,
        ..ticket
      },
      Ticket {
        client_endpoint,
        ..ticket
      },
      Ticket {
        server_endpoint,
        ..ticket
      },
      Ticket {
        request: RequestIdentifier(8),
        ..ticket
      },
    ] {
      assert_eq!(route.cancel(boot.root, wrong), Err(Failure::Stale));
      assert_eq!(route.call, pending);
    }

    let cancelled = route.cancel(boot.root, ticket)?;
    assert_eq!(
      cancelled,
      Receipt {
        packet,
        outcome: Outcome::Cancelled
      }
    );
    assert_eq!(route.call.reserved(), Ok(0));
    assert_eq!(route.cancel(boot.root, ticket), Err(Failure::Stale));
    assert_eq!(route.detach(ticket.server), Ok(None));
    assert_eq!(
      route.take(boot.root, packet.identifier),
      Ok(Some(cancelled))
    );
    assert_eq!(route.call.reserved(), Ok(0));
    Ok(())
  }
}
