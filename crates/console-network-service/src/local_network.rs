//! A single exchange on the isolated QEMU LAN. Only the service interprets
//! the datagrams and owns its socket. The host supplies a bounded frame link.

mod dhcp;
mod echo;
mod protocol;
mod resolver;
#[cfg(test)]
mod tests;

use crate::{ApplicationWork, Host, Protocol, ServiceError, ServiceStop, WakeSignals, serve};
use console_core_effect::Cause;
use console_core_networking::interface::{
  Configuration, Interface, SocketHandle, SocketSet, SocketStorage,
};
use console_core_networking::socket::user_datagram_protocol::{
  PacketBuffer, PacketMetadata, ReceiveError, Socket,
};
use console_core_networking::wire::{
  EthernetAddress, HardwareAddress, InternetAddress, InternetEndpoint, InternetSubnet,
};
use console_core_state_machine::portable::Effect;
pub use echo::echo;
pub use protocol::{Attempt, Resource, Response};
use protocol::{Command, Datagram, Phase};

pub const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
  Frame,
  Socket,
}

struct Exchange {
  attempt: Attempt,
  phase: Option<Phase>,
  socket: SocketHandle,
}

impl Protocol for Exchange {
  type Error = Error;

  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Error> {
    let socket = sockets
      .get_mut::<Socket<'_>>(self.socket)
      .map_err(|_| Error::Socket)?;
    let mut transport = Transport { interface, socket };
    let next = protocol::poll(self.attempt, self.phase).run(&mut transport)?;
    self.phase = Some(next);
    let Ok(queued) = socket.send_queue();

    Ok(match (next, queued) {
      (Phase::Answer(_), 0) => ApplicationWork::Finished,
      (Phase::Answer(_), _) => ApplicationWork::MorePending,
      _ => ApplicationWork::Drained,
    })
  }
}

#[must_use = "run one protocol exchange over a scoped frame link"]
pub fn download<H: Host>(
  attempt: Attempt,
) -> impl Effect<Response, Cause<ServiceError<H::Error, Error>>, H> {
  move |host: &mut H| {
    let mut rx = [0; 1536];
    let mut tx = [0; 300];
    let mut incoming = [PacketMetadata::EMPTY];
    let mut outgoing = [PacketMetadata::EMPTY];
    let Ok(read) = PacketBuffer::new(&mut incoming, &mut rx);
    let Ok(write) = PacketBuffer::new(&mut outgoing, &mut tx);
    let Ok(mut udp) = Socket::new(read, write);
    udp
      .bind(68_u16)
      .map_err(|_| Cause::Fail(ServiceError::Protocol(Error::Socket)))?;
    let mut storage = [SocketStorage::EMPTY];
    let Ok(mut sockets) = SocketSet::new(&mut storage);
    let socket = sockets
      .try_add(udp)
      .map_err(|_| Cause::Fail(ServiceError::Protocol(Error::Socket)))?;
    let mut exchange = Exchange {
      attempt,
      phase: None,
      socket,
    };
    let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress(MAC)));
    let signals = WakeSignals::default();
    let stop = serve(&signals, configuration, sockets, &mut exchange).run(host)?;

    match (stop, exchange.phase) {
      (ServiceStop::Shutdown, _) => Err(Cause::Interrupt),
      (ServiceStop::Drained, Some(Phase::Answer(answer))) => Ok(answer),
      (ServiceStop::Drained, _) => Err(Cause::Fail(ServiceError::UnexpectedCompletion)),
    }
  }
}

fn receive<'a>(socket: &'a mut Socket<'_>) -> Result<Option<Datagram<'a>>, Error> {
  let (bytes, source) = match socket.receive() {
    Ok(packet) => packet,
    Err(ReceiveError::Exhausted) => return Ok(None),
    Err(ReceiveError::Truncated) => return Err(Error::Frame),
  };

  match source.endpoint.addr {
    InternetAddress::InternetProtocolVersion4(address) => Ok(Some(Datagram {
      address: address.octets(),
      port: source.endpoint.port,
      bytes,
    })),
    InternetAddress::InternetProtocolVersion6(_) => Ok(None),
  }
}

struct Transport<'a, 'buffers> {
  interface: &'a mut Interface,
  socket: &'a mut Socket<'buffers>,
}

impl protocol::Socket for Transport<'_, '_> {
  fn receive(&mut self) -> Result<Option<Datagram<'_>>, Error> {
    receive(self.socket)
  }

  fn send(&mut self, command: Command) -> Result<(), Error> {
    match command {
      Command::Discover(attempt) => {
        let Ok(transaction) = attempt.transaction();
        send_discovery(self.interface, self.socket, transaction)
      }
      Command::Lease(port) => {
        let transaction = u32::from(port).to_be_bytes();
        let Ok(packet) = dhcp::request(transaction, protocol::CLIENT);
        self.transmit([255; 4], 67, &packet)
      }
      Command::Resolve(port) => self.resolve(port),
      Command::Fetch(resource) => self.fetch(resource),
      Command::Acknowledge(port) => self.transmit(resolver::SERVER, port, &[0, 4, 0, 1]),
    }
  }
}

impl Transport<'_, '_> {
  fn transmit(&mut self, address: [u8; 4], port: u16, bytes: &[u8]) -> Result<(), Error> {
    let Ok(peer) = InternetAddress::v4(address);
    let Ok(destination) = InternetEndpoint::new(peer, port);
    self
      .socket
      .send_slice(bytes, destination)
      .map_err(|_| Error::Socket)
  }

  fn resolve(&mut self, port: u16) -> Result<(), Error> {
    let Ok(()) = self.socket.close();
    self.socket.bind(port).map_err(|_| Error::Socket)?;
    let mut storage = [0; 30];
    let question = resolver::query(port, &mut storage)?;
    let Ok((server, packet)) = question.datagram();
    self
      .socket
      .send_slice(packet, server)
      .map_err(|_| Error::Socket)
  }

  fn fetch(&mut self, resource: Resource) -> Result<(), Error> {
    let query: &[u8] = match resource {
      Resource::Token => b"\x00\x01fresh.bin\x00octet\x00",
      Resource::First => b"\x00\x01demo.001\x00octet\x00",
      Resource::Last => b"\x00\x01demo.002\x00octet\x00",
    };
    self.transmit(resolver::SERVER, 69, query)
  }
}

fn send_discovery(
  interface: &mut Interface,
  socket: &mut Socket<'_>,
  transaction: [u8; 4],
) -> Result<(), Error> {
  configure(interface)?;
  let Ok(broadcast) = InternetAddress::v4([255; 4]);
  let Ok(destination) = InternetEndpoint::new(broadcast, 67);
  let Ok(discovery) = dhcp::discover(transaction);
  socket
    .send_slice(&discovery, destination)
    .map_err(|_| Error::Socket)?;
  Ok(())
}

fn configure(interface: &mut Interface) -> Result<(), Error> {
  let Ok(local) = InternetAddress::v4(protocol::CLIENT);
  let Ok(subnet) = InternetSubnet::new(local, 24);
  let result = core::cell::Cell::new(Err(Error::Socket));
  interface
    .update_internet_addresses(|addresses| {
      result.set(addresses.try_push(subnet).map_err(|_| Error::Socket));
    })
    .map_err(|_| Error::Socket)?;
  result.into_inner()
}
