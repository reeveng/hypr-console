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
use core::cmp::Ordering;

const FIRST: Packet = Packet {
  identifier: RequestIdentifier(1),
  operation: None,
  value: 0,
};
const AGAIN: Packet = Packet {
  identifier: RequestIdentifier(2),
  ..FIRST
};
const RETIRED: Receipt = Receipt {
  packet: FIRST,
  outcome: Outcome::PeerExited,
};
const ABORTED: Receipt = Receipt {
  packet: AGAIN,
  outcome: Outcome::PeerExited,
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

    match (first.map(|claimed| claimed.cmp(&receipt)), second) {
      (Some(Ordering::Equal), None) => Ok(()),
      (Some(Ordering::Less | Ordering::Greater) | None, None) | (Some(_) | None, Some(_)) => {
        Err(Failure::Stale)
      }
    }
  }

  fn disconnect(
    &mut self,
    boot: &mut Boot,
    server: ProcessId,
    end: ChannelHandle,
  ) -> Result<(), Failure> {
    let refund = self.route.detach(server)?;
    boot.kernel.close(end.process, end.handle)?;

    match refund {
      Some(RETIRED) => Ok(()),
      Some(_) | None => Err(Failure::Stale),
    }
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

fn expect_stale(reply: Result<Receipt, Failure>) -> Result<(), Failure> {
  match reply {
    Err(Failure::Stale) => Ok(()),
    Ok(_) | Err(Failure::Offline | Failure::Busy | Failure::Revoked | Failure::Transport(_)) => {
      Err(Failure::Stale)
    }
  }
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
    expect_stale(crossed)?;
    Ok(Pending {
      server,
      first,
      second,
      late,
    })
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
    self.withdrawn.claim(RETIRED)?;
    self.live.claim(RETIRED)?;
    let Ok(extra) = self.withdrawn.route.revoke();

    match extra {
      None => Ok(pending.late),
      Some(Receipt { .. }) => Err(Failure::Stale),
    }
  }

  pub(super) fn retry(&mut self, late: Ticket) -> Result<Retry, Failure> {
    let server = Peer::start(&mut self.boot)?;
    self.check_reconnect_limit(&server)?;
    let ticket = self.live.submit(&mut self.boot, AGAIN)?;
    let stale = self
      .live
      .route
      .reply(&mut self.boot.kernel, server.process.id, late, 0);
    expect_stale(stale)?;
    Ok(Retry { server, ticket })
  }

  fn check_reconnect_limit(&mut self, server: &Peer) -> Result<(), Failure> {
    let _client = self.live.connect(&mut self.boot, server)?;
    let before = self.boot.kernel.object_count()?;
    let denied = self.withdrawn.connect(&mut self.boot, server);

    match denied {
      Err(Failure::Revoked) => {}
      Ok(_) | Err(Failure::Offline | Failure::Busy | Failure::Stale | Failure::Transport(_)) => {
        return Err(Failure::Revoked);
      }
    }

    let after = self.boot.kernel.object_count()?;

    match before.abs_diff(after) {
      0 => Ok(()),
      1.. => Err(Failure::Revoked),
    }
  }

  pub(super) fn finish(mut self, retry: Retry, address: u64) -> Result<(), Failure> {
    let server = retry.server.process.id;
    let result = self
      .live
      .route
      .reply(&mut self.boot.kernel, server, retry.ticket, address)?;

    match result {
      Receipt {
        packet: AGAIN,
        outcome: Outcome::Reply(value),
      } => match value.abs_diff(address) {
        0 => self.live.claim(result)?,
        1.. => return Err(Failure::Stale),
      },
      _ => return Err(Failure::Stale),
    }

    let extra = self.live.route.detach(server)?;

    match extra {
      Some(Receipt { .. }) => return Err(Failure::Busy),
      None => {}
    }

    retry.server.stop(&mut self.boot)?;
    self.close()
  }

  pub(super) fn abort_retry(mut self, retry: Retry) -> Result<(), Failure> {
    let server = retry.server.process.id;
    retry.server.stop(&mut self.boot)?;
    let refund = self.live.route.detach(server)?;

    match refund {
      Some(ABORTED) => self.live.claim(ABORTED)?,
      Some(_) | None => return Err(Failure::Stale),
    }

    self.close()
  }

  pub(super) fn close(mut self) -> Result<(), Failure> {
    self.live.peer.stop(&mut self.boot)?;
    self.withdrawn.peer.stop(&mut self.boot)?;
    let after = self
      .boot
      .kernel
      .budget(self.boot.root, self.boot.root_job)?;
    let remaining = self.boot.kernel.object_count()?;

    match (
      after.share.0.abs_diff(self.budget.share.0),
      after.charged.0.abs_diff(self.budget.charged.0),
      remaining.abs_diff(self.objects),
    ) {
      (0, 0, 0) => Ok(()),
      _ => Err(Failure::Busy),
    }
  }
}
