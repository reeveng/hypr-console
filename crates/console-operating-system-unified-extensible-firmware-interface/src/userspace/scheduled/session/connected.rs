//! QEMU-only composition of the document transfer contract. The two
//! provider slots are reused only after the storage tasks have been reaped.
//! A denied transfer never opens the network device. A confirmed transfer
//! has one link session, two sends, at most 32 receives and no retry.

use super::{Document, Error, Host, Installed, ResultOfCall, damaged};
use crate::{
  serial::{PrimarySerialPort, Serial},
  userspace::scheduled::{
    AddressSpace, Kernel, Task, Turn,
    context::Context,
    frame::{Call, Entry},
  },
  virtio_network,
};
use console_core_state_machine::{identity::Grant, portable::Effect};
use console_operating_system_consoleos::{
  document_transfer::{Failure, Network, Transfer},
  interprocess_communication::{
    Packet, RequestIdentifier,
    block::Volume,
    document_store::Recovery,
    supervised::{Route, Ticket},
  },
};
use core::fmt::Write;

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
  disk: &'a mut crate::virtio_block::recovery::Disk,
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
    match self.initial {
      None => return Ok(()),
      Some(_) => {}
    }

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
    self.volume.0.close().map_err(|_| Error::Transport)?;
    let mut network = Connection {
      host,
      request: volume.generation,
    };
    let _confirmed = transfer
      .send_confirmed(grant)
      .run(&mut network)
      .map_err(|_| Error::Transport)?;
    let _success = writeln!(
      Serial,
      "console-kernel: isolated network confirmed 8 document bytes\r"
    );
    Ok(())
  }
}

struct Connection<'a, 'space, 'cpu> {
  host: &'a mut Host<'space, 'cpu>,
  request: u64,
}

impl Network for Connection<'_, '_, '_> {
  fn echo(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Failure> {
    self.exchange(bytes).map_err(|error| {
      let _diagnostic = writeln!(
        Serial,
        "console-kernel: network exchange failed {error:?}\r"
      );
      Failure::Network
    })
  }
}

impl Connection<'_, '_, '_> {
  fn exchange(&mut self, bytes: [u8; 8]) -> Result<[u8; 8], Error> {
    self.host.with_pair(PROTOCOL, LINK, |kernel, turn, tasks| {
      let [service, link] = tasks.spaces;
      let pair = Pair {
        protocol: tasks.service,
        driver: tasks.driver,
        service,
        link,
        request: self.request,
      };
      pair.run(kernel, turn, bytes)
    })
  }
}

struct Pair<'a> {
  protocol: &'a mut Task,
  driver: &'a mut Task,
  service: &'a mut AddressSpace,
  link: &'a mut AddressSpace,
  request: u64,
}

fn network_error(error: virtio_network::Error) -> Error {
  let _diagnostic = writeln!(Serial, "console-kernel: network device failed {error:?}\r");
  Error::Transport
}

impl Pair<'_> {
  fn run(
    mut self,
    kernel: &mut Kernel,
    turn: &mut Turn<'_>,
    bytes: [u8; 8],
  ) -> Result<[u8; 8], Error> {
    let Ok(first) = self.protocol.endpoint();
    let Ok(second) = self.driver.endpoint();
    let Ok(mut route) = Route::new(first.process);
    let _endpoint = route
      .bind(second.process, || Ok((first, second)))
      .map_err(|_| Error::Transport)?;
    let _service = writeln!(
      Serial,
      "console-kernel: ring-3 network protocol {:?} root {:#x} entry {:#x}\r",
      first.process, self.protocol.root, self.protocol.context.instruction
    );
    let _link = writeln!(
      Serial,
      "console-kernel: ring-3 network driver {:?} root {:#x} entry {:#x}\r",
      second.process, self.driver.root, self.driver.context.instruction
    );
    let mut device = virtio_network::Session::open(self.request).map_err(network_error)?;
    let result = self.dispatch(kernel, turn, &mut route, &mut device, bytes);
    let Ok(_settled) = route.revoke();
    device.close().map_err(network_error)?;
    result
  }

  fn dispatch(
    &mut self,
    kernel: &mut Kernel,
    turn: &mut Turn<'_>,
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
      let call = self.protocol.next_call(turn)?;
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
        .submit_with_payload(kernel, client, packet, length)
        .map_err(|_| Error::Transport)?;
      let reply = self
        .frame(device, turn, packet, value)
        .and_then(|count| self.reply(kernel, route, ticket, count));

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

  fn frame(
    &mut self,
    device: &mut virtio_network::Session,
    turn: &mut Turn<'_>,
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
      extension: 0,
    });
    self.driver.context = context;
    let slot = self.link.scratch::<60>()?;
    let original = *self.service.scratch::<60>()?;

    match packet.value {
      wire::SEND => *slot = original,
      wire::RECEIVE => slot.fill(0),
      _ => return Err(Error::Transport),
    }

    let command = self.driver.next_call(turn)?;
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
      (wire::RECEIVE, wire::POLL_RECEIVE, 0) => device.receive(target).map_err(network_error)?,
      _ => return Err(Error::Transport),
    };
    let snapshot = *target;
    let Ok(()) = self.driver.context.respond(count);
    let done = self.driver.next_call(turn)?;
    let expected = count.max(length);
    let returned = *self.link.scratch::<60>()?;
    ((done.argument, done.action, done.value, returned)
      == (number, wire::DONE, expected, snapshot))
      .then_some(count)
      .ok_or(Error::Transport)
  }
}
