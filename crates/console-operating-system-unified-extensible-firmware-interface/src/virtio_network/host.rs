//! Bounded polling host. During the first attempt the driver stalls after
//! publishing a transmit descriptor. Only the independent timer advances.

use super::protocol::{self, Attempt, Command, Datagram, Phase, Resource, Response};
use super::{Error, MAC, device::Adapter, dhcp, resolver, ring::Watchdog};
use crate::timer::{self, LocalInterruptTimer};
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_effect::{Cause, portable::Effect};
use console_core_iteration::reject::*;
use console_core_networking::interface::{
  Configuration, Interface, SocketHandle, SocketSet, SocketStorage,
};
use console_core_networking::socket::user_datagram_protocol::{
  PacketBuffer, PacketMetadata, ReceiveError, Socket,
};
use console_core_networking::time::Instant;
use console_core_networking::wire::{
  EthernetAddress, HardwareAddress, InternetAddress, InternetEndpoint, InternetSubnet,
};
use console_core_never::Never;
use console_network_service::{
  ApplicationWork, Host, Observation, ServiceError, Wait, WakeSignals, serve,
};

struct Network {
  base: u64,
  attempt: Attempt,
  phase: Option<Phase>,
  socket: SocketHandle,
  started: u64,
  watchdog: Watchdog,
}

fn clock() -> Result<u64, Never> {
  let Ok(()) = timer::allow_delivery();
  LocalInterruptTimer::run(timer::ticks())
}

impl Host for Network {
  type NetworkDevice = Adapter;
  type Error = Error;

  fn open_device(&mut self) -> Result<Adapter, Error> {
    Adapter::open(self.base)
  }

  fn close_device(device: Adapter) -> Result<(), Error> {
    device.close()
  }

  fn wait(
    &mut self,
    device: &mut Adapter,
    signals: &WakeSignals,
    plan: Wait,
  ) -> Result<Observation, Error> {
    let Ok(outstanding) = device.transmitting();

    match (self.phase, outstanding) {
      (Some(Phase::Answer(_)), None) => Ok(Observation::Shutdown),
      (Some(Phase::Answer(_)), Some(_))
      | (
        Some(Phase::Waiting(_) | Phase::Leasing(..) | Phase::Resolving(..) | Phase::Fetching(_))
        | None,
        _,
      ) => self.wait_for_progress(device, signals, plan, outstanding),
    }
  }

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
    Ok(ApplicationWork::Drained)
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
    let Ok(question) = resolver::query(port);
    self.transmit(resolver::SERVER, 53, &question)
  }

  fn fetch(&mut self, resource: Resource) -> Result<(), Error> {
    let Ok(()) = crate::input::line(format_args!("Resolved console.test"));
    let query: &[u8] = match resource {
      Resource::Token => b"\x00\x01fresh.bin\x00octet\x00",
      Resource::First => b"\x00\x01demo.001\x00octet\x00",
      Resource::Last => b"\x00\x01demo.002\x00octet\x00",
    };
    self.transmit(resolver::SERVER, 69, query)
  }
}

fn elapsed_millis(elapsed: u64) -> Result<u32, Error> {
  let delta = u32::try_from(elapsed).map_err(|_| Error::Timeout)?;
  (delta < 1024).then_some(()).ok_or(Error::Timeout)?;
  Ok(delta)
}

impl Network {
  fn observe_completion(
    &mut self,
    device: &mut Adapter,
    signals: &WakeSignals,
    outstanding: Option<u16>,
    tick: u64,
  ) -> Result<(), Error> {
    let completion = match (self.attempt, outstanding) {
      (Attempt::Stall, Some(_)) => None,
      (Attempt::Stall, None) | (Attempt::Replace | Attempt::Fetch(..), _) => device.poll()?,
    };
    let Ok(in_flight) = device.transmitting();
    self
      .watchdog
      .observe(in_flight, tick)
      .map_err(|_| Error::Stalled)?;
    let _notified = completion.map(|()| signals.device_ready());
    Ok(())
  }

  fn sample_device(
    &mut self,
    device: &mut Adapter,
    signals: &WakeSignals,
    outstanding: Option<u16>,
  ) -> Result<Instant, Error> {
    let Ok(tick) = clock();
    let elapsed = tick.within_limits_subtract(self.started);
    let delta = elapsed_millis(elapsed)?;
    let Ok(now) = Instant::from_millis(delta);
    self.observe_completion(device, signals, outstanding, tick)?;
    Ok(now)
  }

  fn wait_for_progress(
    &mut self,
    device: &mut Adapter,
    signals: &WakeSignals,
    plan: Wait,
    outstanding: Option<u16>,
  ) -> Result<Observation, Error> {
    for _ in 0..2_000_000 {
      let now = self.sample_device(device, signals, outstanding)?;

      let Ok(pending) = signals.pending();

      let Ok(wake) = ready(plan, pending, now);

      match wake {
        Some(observation) => return Ok(observation),
        None => core::hint::spin_loop(),
      }
    }

    Err(Error::Timeout)
  }
}

fn ready(plan: Wait, pending: Option<()>, now: Instant) -> Result<Option<Observation>, Never> {
  Ok(match (plan, pending) {
    (Wait::Continue, _) | (_, Some(())) => Some(Observation::Ready(now)),
    (Wait::Until(deadline), None) => deadline
      .reject(|due| now < *due)
      .map(|_| Observation::Ready(now)),
  })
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

pub(super) fn exchange(base: u64, attempt: Attempt) -> Result<[u8; 4], Error> {
  let response = download(base, attempt)?;

  match response {
    Response::Value(value) => Ok(value),
    Response::Part(_) => Err(Error::Frame),
  }
}

pub(super) fn download(base: u64, attempt: Attempt) -> Result<Response, Error> {
  let mut rx = [0; 1536];
  let mut tx = [0; 300];
  let mut incoming = [PacketMetadata::EMPTY];
  let mut outgoing = [PacketMetadata::EMPTY];
  let Ok(read) = PacketBuffer::new(&mut incoming, &mut rx);
  let Ok(write) = PacketBuffer::new(&mut outgoing, &mut tx);
  let Ok(mut udp) = Socket::new(read, write);
  udp.bind(68_u16).map_err(|_| Error::Socket)?;
  let mut storage = [SocketStorage::EMPTY];
  let Ok(mut sockets) = SocketSet::new(&mut storage);
  let socket = sockets.try_add(udp).map_err(|_| Error::Socket)?;
  let Ok(started) = clock();
  let host = Network {
    base,
    attempt,
    phase: None,
    socket,
    started,
    watchdog: Watchdog::default(),
  };
  serve_clients(sockets, host)
}

fn serve_clients(sockets: SocketSet<'_>, mut host: Network) -> Result<Response, Error> {
  let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress(MAC)));
  let signals = WakeSignals::default();

  match serve(&signals, configuration, sockets).run(&mut host) {
    Ok(()) => match host.phase {
      Some(Phase::Answer(response)) => Ok(response),
      Some(
        Phase::Waiting(_) | Phase::Leasing(..) | Phase::Resolving(..) | Phase::Fetching(_),
      )
      | None => Err(Error::Timeout),
    },
    Err(Cause::Fail(ServiceError::Host(error))) => Err(error),
    Err(_) => Err(Error::Scope),
  }
}
