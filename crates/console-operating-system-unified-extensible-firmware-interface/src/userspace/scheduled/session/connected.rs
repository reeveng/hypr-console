//! QEMU-only composition of an approved export and an optional local copy.
//! After confirmation each pair owns its pages, jobs, route and deadlines.
//! A denied transfer never opens the network device. A confirmed transfer
//! has one link session, two sends, at most 32 receives and no retry.

use super::{Document, Error, Host, Installed, ResultOfCall, damaged};
use crate::{
  serial::{PrimarySerialPort, Serial},
  userspace::scheduled::{
    AddressSpace, Kernel, Task,
    context::Context,
    driver,
    frame::{Call, Entry},
    providers::{self, Behavior, Dispatch, Pool},
  },
  virtio_block::recovery::{Disk, command::Location},
  virtio_network,
};
use console_core_state_machine::{identity::Grant, portable::Effect};
use console_operating_system_consoleos::{
  document_transfer::{Failure, Network, Transfer},
  interprocess_communication::{
    Packet, RequestIdentifier,
    block::Volume,
    document_store::{Commit, Recovery},
    supervised::{Route, Ticket},
  },
};
use core::{fmt::Write, future::poll_fn, task::Poll};

#[path = "../../../../native-storage/network_wire.rs"]
mod wire;

const PROTOCOL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/native-network.bin"));
const LINK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/native-link.bin"));
const _: () = assert!(wire::FRAME == crate::userspace::paging::STACK_TOP - 4096);

impl super::Services {
  pub(crate) const LOCAL_ECHO: Self = Self {
    transfer: Some(Installed::transfer),
  };
}

struct Reopen<'a, 'space, 'cpu> {
  host: &'a mut Host<'space, 'cpu>,
  volume: Volume,
  disk: &'a mut Disk,
}

impl Recovery for Reopen<'_, '_, '_> {
  type Error = Error;

  fn reopen(&mut self) -> Result<Option<Document>, Error> {
    match self.host.execute(self.disk, self.volume, None, None)? {
      ResultOfCall::Verified(document) => Ok(document),
      ResultOfCall::Committed(_) => Err(damaged()),
    }
  }
}

impl Installed {
  pub(in crate::userspace::scheduled) fn transfer(
    &mut self,
    host: &mut Host<'_, '_>,
  ) -> Result<(), Error> {
    let document = match self.initial {
      None => return Ok(()),
      Some(document) => document,
    };

    let mut serial = PrimarySerialPort;
    let Ok(()) = serial.discard_input();
    let _prompt = writeln!(
      Serial,
      "console-kernel: send reopened document to isolated QEMU gateway [y once, n deny]\r"
    );
    let Ok(answer) = serial.answer();

    match answer {
      Some(b'y') => {}
      _ => {
        let _denied = writeln!(Serial, "console-kernel: network transfer denied\r");
        return Ok(());
      }
    }

    let volume = self.next_volume()?;
    let grant = Grant(volume.generation);
    let settings = self.programs.settings(self.context)?;
    let bytes = <[u8; 16]>::try_from(settings.bytes).map_err(|_| damaged())?;
    let mut transfer = Transfer::approve(grant, bytes).map_err(|_| damaged())?;
    let mut source = Reopen {
      host,
      volume,
      disk: &mut self.volume.0,
    };
    transfer
      .confirm(grant)
      .run(&mut source)
      .map_err(|_| damaged())?;
    let Ok(()) = serial.discard_input();
    let _prompt = writeln!(
      Serial,
      "console-kernel: save local copy during echo [s save, b save with stalled block driver, l save with stalled link driver, n skip]\r"
    );
    let Ok(choice) = serial.answer();
    let (copy, link) = match choice {
      Some(b's') => (Some(Behavior::Run), Behavior::Run),
      Some(b'b') => (Some(Behavior::Stall), Behavior::Run),
      Some(b'l') => (Some(Behavior::Run), Behavior::Stall),
      _ => (None, Behavior::Run),
    };
    let save = match copy {
      Some(behavior) => Some(Save {
        document,
        volume: self.next_volume()?,
        behavior,
      }),
      None => None,
    };
    let before = host.kernel.object_count()?;
    let cpu = Dispatch::new(host.kernel, &mut host.turn);
    let local = save_copy(save, &mut host.storage, &cpu, &mut self.volume.0);
    let (saved, sent) = providers::alongside(local, |advance| {
      let mut network = Connection {
        pool: host.network.borrow(),
        cpu: &cpu,
        advance,
        request: volume.generation,
        link,
      };
      match transfer.send_confirmed(grant).run(&mut network) {
        Ok(_) => {
          let _success = writeln!(
            Serial,
            "console-kernel: isolated network confirmed 8 document bytes\r"
          );
          Ok(())
        }
        Err(Failure::Expired) => {
          let _failed = writeln!(
            Serial,
            "console-kernel: network transfer timed out without retry\r"
          );
          Ok(())
        }
        Err(_) => Err(Error::Transport),
      }
    });
    let after = host.kernel.object_count()?;
    (before == after).then_some(()).ok_or(Error::Accounting)?;
    saved.and(sent)
  }
}

struct Save {
  document: Document,
  volume: Volume,
  behavior: Behavior,
}

async fn save_copy(
  save: Option<Save>,
  storage: &mut Pool<'_>,
  cpu: &Dispatch<'_, '_>,
  disk: &mut Disk,
) -> Result<(), Error> {
  let copy = match save {
    Some(request) => request,
    None => return Ok(()),
  };
  let target = driver::Target {
    disk,
    location: Location::Copy,
    behavior: copy.behavior,
  };
  let result = storage
    .attempt(cpu, target, copy.volume, Some(copy.document), None)
    .await;
  let outcome = match result {
    Ok(ResultOfCall::Committed(Commit::Published)) => "flushed",
    Ok(ResultOfCall::Committed(Commit::Recovered)) => "reopened",
    Ok(_) => return Err(damaged()),
    Err(Error::DispatchLimit) => "timed out",
    Err(error) => return Err(error),
  };
  let _trace = writeln!(Serial, "console-kernel: local copy {outcome}\r");
  Ok(())
}

struct Connection<'a, 'space, 'cpu> {
  pool: Pool<'a>,
  cpu: &'a Dispatch<'space, 'cpu>,
  advance: &'a mut dyn FnMut(),
  request: u64,
  link: Behavior,
}

impl Network for Connection<'_, '_, '_> {
  fn echo(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Failure> {
    let send = self
      .pool
      .with_pair(self.cpu, PROTOCOL, LINK, async |tasks| {
        let [service, link] = tasks.spaces;
        let pair = Pair {
          protocol: tasks.service,
          driver: tasks.driver,
          service,
          link,
          request: self.request,
          behavior: self.link,
          driver_traps: providers::DRIVER_TRAPS,
        };
        pair.run(self.cpu, bytes).await
      });
    providers::run_with(send, self.advance).map_err(|error| {
      let _diagnostic = writeln!(
        Serial,
        "console-kernel: network exchange failed {error:?}\r"
      );
      match error {
        Error::DispatchLimit => Failure::Expired,
        _ => Failure::Network,
      }
    })
  }
}

struct Pair<'a> {
  protocol: &'a mut Task,
  driver: &'a mut Task,
  service: &'a mut AddressSpace,
  link: &'a mut AddressSpace,
  driver_traps: u32,
  behavior: Behavior,
  request: u64,
}

fn network_error(error: virtio_network::Error) -> Error {
  let _diagnostic = writeln!(Serial, "console-kernel: network device failed {error:?}\r");
  Error::Transport
}

// The session's poll budget covers receives and final transmit retirement.
// A pending observation hands the next turn to the independent storage pair.
async fn poll_device<T>(
  mut sample: impl FnMut() -> Result<Poll<T>, virtio_network::Error>,
) -> Result<T, virtio_network::Error> {
  poll_fn(|_| {
    let observation = sample();

    match observation {
      Ok(Poll::Pending) => Poll::Pending,
      Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
      Err(error) => Poll::Ready(Err(error)),
    }
  })
  .await
}

impl Pair<'_> {
  async fn run(mut self, cpu: &Dispatch<'_, '_>, bytes: [u8; 8]) -> Result<[u8; 8], Error> {
    let Ok(first) = self.protocol.endpoint();
    let Ok(second) = self.driver.endpoint();
    let Ok(mut route) = Route::new(first.process);
    let _endpoint = route
      .bind(second.process, || Ok((first, second)))
      .map_err(|_| Error::Transport)?;
    let _service = writeln!(
      Serial,
      "console-kernel: ring-3 network protocol {:?} root {:#x} endpoint {:?} entry {:#x}\r",
      first.process, self.protocol.root, first.handle, self.protocol.context.instruction
    );
    let _link = writeln!(
      Serial,
      "console-kernel: ring-3 network driver {:?} root {:#x} endpoint {:?} entry {:#x}\r",
      second.process, self.driver.root, second.handle, self.driver.context.instruction
    );
    let mut device = virtio_network::Session::open(self.request).map_err(network_error)?;
    let result = self.dispatch(cpu, &mut route, &mut device, bytes).await;
    let Ok(_settled) = route.revoke();
    let drained = poll_device(|| device.poll_drain()).await;
    device.close().map_err(network_error)?;
    drained.map_err(network_error)?;
    let confirmed = result?;
    let _usage = writeln!(
      Serial,
      "console-kernel: document exchange {:?} sent {} received {} payload bytes\r",
      first.process, bytes.len(), confirmed.len()
    );
    Ok(confirmed)
  }

  async fn dispatch(
    &mut self,
    cpu: &Dispatch<'_, '_>,
    route: &mut Route,
    device: &mut virtio_network::Session,
    bytes: [u8; 8],
  ) -> Result<[u8; 8], Error> {
    let Ok(handle) = self.protocol.endpoint.wire_number();
    let Ok(()) = self.protocol.context.supply(Entry {
      call: Call {
        handle,
        argument: self.request,
        action: 0,
        value: u64::from_le_bytes(bytes),
        extra: 0,
      },
      extension: 0,
    });
    let mut sends = 0_u8;
    let mut remaining = 0_u64;

    for index in 1..=(2 * (1 + wire::RECEIVE_LIMIT) + 1) {
      let call = self.protocol.next_call(cpu).await?;
      (call.argument == self.request)
        .then_some(())
        .ok_or(Error::Transport)?;
      let action = call.action;
      let value = call.value;

      match (action, value, sends) {
        (wire::CONFIRMED, echoed, 2) if remaining < wire::RECEIVE_LIMIT => {
          return Ok(echoed.to_le_bytes());
        }
        (wire::SEND, wire::FRAME_BYTES, 0..=1) if remaining < wire::RECEIVE_LIMIT => {
          sends += 1;
          remaining = wire::RECEIVE_LIMIT;
        }
        (wire::RECEIVE, 0, 1..=2) => {
          remaining = remaining.checked_sub(1).ok_or(Error::DispatchLimit)?;
        }
        (wire::FAILED, _, _) => return Err(Error::Program),
        _ => return Err(Error::Transport),
      }

      let packet = Packet {
        identifier: RequestIdentifier(index),
        value: action,
        operation: None,
      };
      let length = u32::try_from(value).map_err(|_| Error::Transport)?;
      let client = self.protocol.process.id;
      let ticket = route
        .submit_with_payload(&mut *cpu.kernel()?, client, packet, length)
        .map_err(|_| Error::Transport)?;
      let reply = self
        .frame(device, cpu, packet, value)
        .await
        .and_then(|count| self.reply(&mut *cpu.kernel()?, route, ticket, count));

      match reply {
        Ok(count) => {
          let _receipt = route
            .take(client, packet.identifier)
            .map_err(|_| Error::Transport)?
            .ok_or(Error::Transport)?;
          let Ok(()) = self.protocol.context.respond(count);
        }
        Err(error) => {
          let _refund = route.cancel(client, ticket).map_err(|_| Error::Transport)?;
          let _receipt = route
            .take(client, packet.identifier)
            .map_err(|_| Error::Transport)?;
          return Err(error);
        }
      }
    }

    Err(Error::DispatchLimit)
  }

  fn reply(
    &mut self,
    kernel: &mut Kernel,
    route: &mut Route,
    ticket: Ticket,
    count: u64,
  ) -> Result<u64, Error> {
    let bytes = u32::try_from(count).map_err(|_| Error::Transport)?;
    let _receipt = route
      .reply_with_payload(kernel, self.driver.process.id, ticket, count, bytes)
      .map_err(|_| Error::Transport)?;

    match count {
      0 => {}
      _ => {
        let frame = *self.link.scratch::<60>()?;
        let destination = self.service.scratch::<60>()?;
        *destination = frame;
      }
    }

    Ok(count)
  }

  async fn frame(
    &mut self,
    device: &mut virtio_network::Session,
    cpu: &Dispatch<'_, '_>,
    packet: Packet,
    length: u64,
  ) -> Result<u64, Error> {
    let Ok(mut context) = Context::initial(packet.identifier.0);
    let Ok(handle) = self.driver.endpoint.wire_number();
    let Ok(()) = context.supply(Entry {
      call: Call {
        handle,
        argument: packet.identifier.0,
        value: packet.value,
        extra: length,
        action: 0,
      },
      extension: self.behavior.extension(),
    });
    self.driver.context = context;
    let slot = self.link.scratch::<60>()?;
    let original = *self.service.scratch::<60>()?;

    match packet.value {
      wire::SEND => *slot = original,
      wire::RECEIVE => slot.fill(0),
      _ => return Err(Error::Transport),
    }

    let command = self.driver.until_call(cpu, &mut self.driver_traps).await?;
    let number = packet.identifier.0;
    (command.argument == number)
      .then_some(())
      .ok_or(Error::Transport)?;
    let target = self.link.scratch::<60>()?;
    let count = match (packet.value, command.action, command.value) {
      (wire::SEND, wire::POST_SEND, wire::FRAME_BYTES) if *target == original => {
        device.send(&original).map_err(network_error)?;
        0
      }
      (wire::RECEIVE, wire::POLL_RECEIVE, 0) => poll_device(|| device.poll_receive(target))
        .await
        .map_err(network_error)?,
      _ => return Err(Error::Transport),
    };
    let snapshot = *target;
    let Ok(()) = self.driver.context.respond(count);
    let done = self.driver.until_call(cpu, &mut self.driver_traps).await?;
    let expected = count.max(length);
    let returned = *self.link.scratch::<60>()?;
    ((done.argument, done.action, done.value, returned)
      == (number, wire::DONE, expected, snapshot))
      .then_some(count)
      .ok_or(Error::Transport)
  }
}
