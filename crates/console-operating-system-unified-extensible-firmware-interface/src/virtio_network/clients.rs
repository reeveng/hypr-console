//! Exercise the same supervisor on the host and after firmware handover.
//! Each client asks the resident network service for the address it observes.
//! Application request numbers are local to the client.

use console_kernel::handles::{
  Boot, Budget, ByteCount, ChannelHandle, CreatedProcess, HandleValue, Kernel, ProcessId,
};
use console_operating_system_consoleos::interprocess_communication::supervised::{
  Failure, Route, Ticket,
};
use console_operating_system_consoleos::interprocess_communication::{
  Outcome, Packet, Receipt, RequestIdentifier,
};

const FIRST: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: 0,
};
const AGAIN: Packet = Packet {
  identifier: RequestIdentifier(2),
  ..FIRST
};

struct Peer {
  process: CreatedProcess,
  bootstrap: HandleValue,
}

impl Peer {
  fn start(boot: &mut Boot) -> Result<Self, Failure> {
    let process = boot.kernel.create_process(boot.root, boot.root_job)?;
    let handles = boot.kernel.handles(process.id)?;

    match handles.as_slice() {
      [bootstrap] => Ok(Self {
        process,
        bootstrap: *bootstrap,
      }),
      _ => Err(Failure::Offline),
    }
  }

  fn send(&self, boot: &mut Boot, end: HandleValue) -> Result<ChannelHandle, Failure> {
    boot
      .kernel
      .write(boot.root, self.process.channel, &[], &[end])?;
    let message = boot.kernel.read(self.process.id, self.bootstrap)?;

    match (message.bytes.as_slice(), message.handles.as_slice()) {
      ([], [handle]) => Ok(ChannelHandle {
        process: self.process.id,
        handle: *handle,
      }),
      _ => Err(Failure::Offline),
    }
  }

  fn stop(self, boot: &mut Boot) -> Result<(), Failure> {
    boot.kernel.kill(boot.root, self.process.process)?;
    boot.kernel.close(boot.root, self.process.process)?;
    boot.kernel.close(boot.root, self.process.channel)?;
    Ok(())
  }
}

struct Client {
  peer: Peer,
  route: Route,
}

impl Client {
  fn start(boot: &mut Boot) -> Result<Self, Failure> {
    let peer = Peer::start(boot)?;
    let Ok(route) = Route::new(peer.process.id);
    Ok(Self { peer, route })
  }

  fn connect(&mut self, boot: &mut Boot, server: &Peer) -> Result<ChannelHandle, Failure> {
    self.route.bind_with(server.process.id, boot, |context| {
      let (near, far) = context.kernel.create_channel(context.root)?;
      let client = self.peer.send(context, near)?;
      let service = server.send(context, far)?;
      Ok((client, service))
    })
  }

  fn submit(&mut self, boot: &mut Boot, packet: Packet) -> Result<Ticket, Failure> {
    self
      .route
      .submit(&mut boot.kernel, self.peer.process.id, packet)
  }

  fn claim(&mut self, receipt: Receipt) -> Result<(), Failure> {
    let owner = self.peer.process.id;
    let request = receipt.packet.identifier;
    let first = self.route.take(owner, request)?;
    let second = self.route.take(owner, request)?;
    ((first, second) == (Some(receipt), None))
      .then_some(())
      .ok_or(Failure::Stale)
  }

  fn disconnect(
    &mut self,
    boot: &mut Boot,
    server: ProcessId,
    end: ChannelHandle,
  ) -> Result<(), Failure> {
    let refund = self.route.detach(server)?;
    boot.kernel.close(end.process, end.handle)?;
    (refund
      == Some(Receipt {
        packet: FIRST,
        outcome: Outcome::PeerExited,
      }))
    .then_some(())
    .ok_or(Failure::Stale)
  }
}

pub(super) struct Clients {
  boot: Boot,
  budget: Budget,
  objects: u64,
  live: Client,
  withdrawn: Client,
}

pub(super) struct Pending {
  server: Peer,
  first: ChannelHandle,
  second: ChannelHandle,
  late: Ticket,
}

pub(super) struct Retry {
  server: Peer,
  ticket: Ticket,
}

impl Clients {
  pub(super) fn start() -> Result<Self, Failure> {
    let mut boot = Kernel::boot_with_memory_backing(ByteCount(1_048_576), ByteCount(0), 0)?;
    let budget = boot.kernel.budget(boot.root, boot.root_job)?;
    let objects = boot.kernel.object_count()?;
    let live = Client::start(&mut boot)?;
    let withdrawn = Client::start(&mut boot)?;
    Ok(Self {
      boot,
      budget,
      objects,
      live,
      withdrawn,
    })
  }

  pub(super) fn request(&mut self) -> Result<Pending, Failure> {
    let server = Peer::start(&mut self.boot)?;
    let first = self.live.connect(&mut self.boot, &server)?;
    let second = self.withdrawn.connect(&mut self.boot, &server)?;
    let late = self.live.submit(&mut self.boot, FIRST)?;
    let _other = self.withdrawn.submit(&mut self.boot, FIRST)?;
    let crossed = self
      .withdrawn
      .route
      .reply(&mut self.boot.kernel, server.process.id, late, 0);
    (crossed == Err(Failure::Stale))
      .then_some(Pending {
        server,
        first,
        second,
        late,
      })
      .ok_or(Failure::Stale)
  }

  pub(super) fn retire(&mut self, pending: Pending) -> Result<Ticket, Failure> {
    let server = pending.server.process.id;
    pending.server.stop(&mut self.boot)?;
    self
      .live
      .disconnect(&mut self.boot, server, pending.first)?;
    self
      .withdrawn
      .disconnect(&mut self.boot, server, pending.second)?;
    let Ok(extra) = self.withdrawn.route.revoke();
    extra
      .is_none()
      .then_some(pending.late)
      .ok_or(Failure::Stale)
  }

  pub(super) fn retry(&mut self, late: Ticket) -> Result<Retry, Failure> {
    let server = Peer::start(&mut self.boot)?;
    self.check_reconnect_limit(&server)?;
    let receipt = Receipt {
      packet: FIRST,
      outcome: Outcome::PeerExited,
    };
    self.withdrawn.claim(receipt)?;
    self.live.claim(receipt)?;
    let ticket = self.live.submit(&mut self.boot, AGAIN)?;
    let stale = self
      .live
      .route
      .reply(&mut self.boot.kernel, server.process.id, late, 0);
    (stale == Err(Failure::Stale))
      .then_some(Retry { server, ticket })
      .ok_or(Failure::Stale)
  }

  fn check_reconnect_limit(&mut self, server: &Peer) -> Result<(), Failure> {
    let _client = self.live.connect(&mut self.boot, server)?;
    let before = self.boot.kernel.object_count()?;
    let denied = self.withdrawn.connect(&mut self.boot, server);
    (matches!(denied, Err(Failure::Revoked)))
      .then_some(())
      .ok_or(Failure::Revoked)?;
    let after = self.boot.kernel.object_count()?;
    (before == after).then_some(()).ok_or(Failure::Revoked)?;
    Ok(())
  }

  pub(super) fn finish(self, retry: Retry, address: u64) -> Result<(), Failure> {
    let Self {
      mut boot,
      budget,
      objects,
      mut live,
      withdrawn,
    } = self;
    let server = retry.server.process.id;
    let result = live
      .route
      .reply(&mut boot.kernel, server, retry.ticket, address)?;
    let expected = Receipt {
      packet: AGAIN,
      outcome: Outcome::Reply(address),
    };
    (result == expected).then_some(()).ok_or(Failure::Stale)?;
    live.claim(expected)?;
    let extra = live.route.detach(server)?;
    stop_retry_clients(retry, &mut boot, live)?;
    verify_clients_retired(boot, budget, objects, withdrawn, extra)
  }
}

fn stop_retry_clients(retry: Retry, boot: &mut Boot, live: Client) -> Result<(), Failure> {
  retry.server.stop(boot)?;
  live.peer.stop(boot)?;
  Ok(())
}

fn verify_clients_retired(
  mut boot: Boot,
  budget: Budget,
  objects: u64,
  withdrawn: Client,
  extra: Option<Receipt>,
) -> Result<(), Failure> {
  withdrawn.peer.stop(&mut boot)?;
  let after = boot.kernel.budget(boot.root, boot.root_job)?;
  let remaining = boot.kernel.object_count()?;
  let () = extra.is_none().then_some(()).ok_or(Failure::Busy)?;
  ((budget, objects) == (after, remaining))
    .then_some(())
    .ok_or(Failure::Busy)
}
