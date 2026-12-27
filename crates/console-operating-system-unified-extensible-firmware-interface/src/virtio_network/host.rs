//! Bounded polling host. During the first attempt the driver stalls after
//! publishing a transmit descriptor. Only the independent timer advances.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use super::{Error, MAC, device::Adapter, dhcp, ring::Watchdog};
use crate::timer::{self, LocalInterruptTimer};
use console_core_effect::{Cause, portable::Effect};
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

#[derive(Clone, Copy)]
pub(super) enum Attempt {
  Stall,
  Replace,
}

enum Request {
  Start,
  Waiting,
  Answer([u8; 4]),
}

struct Network {
  base: u64,
  attempt: Attempt,
  request: Request,
  socket: SocketHandle,
  started: u64,
  watchdog: Watchdog,
}

impl Attempt {
  fn transaction(self) -> Result<[u8; 4], Never> {
    Ok(match self {
      Self::Stall => *b"NET1",
      Self::Replace => *b"NET2",
    })
  }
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

    match (&self.request, outstanding) {
      (Request::Answer(_), None) => Ok(Observation::Shutdown),
      (Request::Answer(_), Some(_)) | (Request::Start | Request::Waiting, _) => {
        self.wait_for_progress(device, signals, plan, outstanding)
      }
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
    self.process_socket(interface, socket)
  }
}

impl Network {
  fn process_socket(
    &mut self,
    interface: &mut Interface,
    socket: &mut Socket<'_>,
  ) -> Result<ApplicationWork, Error> {
    let Ok(transaction) = self.attempt.transaction();

    match self.request {
      Request::Start => {
        send_discovery(interface, socket, transaction)?;
        self.request = Request::Waiting;
      }
      Request::Waiting => {
        let next = receive_offer(socket, transaction)?;
        self.request = next;
      }
      Request::Answer(_) => {}
    }

    Ok(ApplicationWork::Drained)
  }
}

fn receive_offer(socket: &mut Socket<'_>, transaction: [u8; 4]) -> Result<Request, Error> {
  match socket.receive() {
    Ok((bytes, metadata)) => {
      let Ok(gateway) = InternetAddress::v4([10, 0, 2, 2]);
      let Ok(server) = InternetEndpoint::new(gateway, 67);

      match console_core_computer_concepts::Equality::from(metadata.endpoint == server) {
        console_core_computer_concepts::Equality::Equal => parse_offer(bytes, transaction),
        console_core_computer_concepts::Equality::Unequal => Ok(Request::Waiting),
      }
    }
    Err(ReceiveError::Exhausted) => Ok(Request::Waiting),
    Err(ReceiveError::Truncated) => Err(Error::Frame),
  }
}

fn parse_offer(bytes: &[u8], transaction: [u8; 4]) -> Result<Request, Error> {
  let offer = dhcp::offer(bytes, transaction)?;
  Ok(offer.map_or(Request::Waiting, Request::Answer))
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
      (Attempt::Stall, None) | (Attempt::Replace, _) => device.poll()?,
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
  let Ok(local) = InternetAddress::v4([10, 0, 2, 15]);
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
    request: Request::Start,
    socket,
    started,
    watchdog: Watchdog::default(),
  };
  serve_clients(sockets, host)
}

fn serve_clients(sockets: SocketSet<'_>, mut host: Network) -> Result<[u8; 4], Error> {
  let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress(MAC)));
  let signals = WakeSignals::default();

  match serve(&signals, configuration, sockets).run(&mut host) {
    Ok(()) => match host.request {
      Request::Answer(address) => Ok(address),
      Request::Start | Request::Waiting => Err(Error::Timeout),
    },
    Err(Cause::Fail(ServiceError::Host(error))) => Err(error),
    Err(_) => Err(Error::Scope),
  }
}
