use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::VecDeque;

use console_core_effect::Cause;
use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_effect::portable::Effect;
use console_core_networking::device::{Device, DeviceCapabilities, ReceiveToken, TransmitToken};
use console_core_networking::explicit_answers::{ReceiveReadiness, SendReadiness};
use console_core_networking::interface::{
  Configuration, Interface, SocketHandle, SocketSet, SocketStorage,
};
use console_core_networking::socket::transmission_control_protocol::{Socket, SocketBuffer};
use console_core_networking::time::Instant;
use console_core_networking::wire::{
  EthernetAddress, HardwareAddress, InternetAddress, InternetEndpoint, InternetSubnet,
};
use console_network_service::{
  ApplicationWork, Host, Link, Observation, Protocol, ServiceError, ServiceStop, Wait,
  WakeSignals, serve,
};

const REQUEST: Payload<6> = Payload {
  bytes: *b"legion",
  send_error: TestFault::ClientSend,
  receive_error: TestFault::ServerReceive,
};
const RESPONSE: Payload<7> = Payload {
  bytes: *b"console",
  send_error: TestFault::ServerSend,
  receive_error: TestFault::ClientReceive,
};
const PORT: u16 = 55000;
const SERVER_PORT: u16 = 8080;
const MAX_FRAME: [u8; 1514] = [0; _];

#[derive(Default)]
struct Ethernet<'fixture> {
  incoming: VecDeque<Vec<u8>>,
  outgoing: VecDeque<Vec<u8>>,
  closed: Option<&'fixture Cell<u32>>,
  transmit_capacity: TransmitCapacity,
}

#[derive(Default)]
enum TransmitCapacity {
  #[default]
  Available,
  Exhausted,
}

struct Incoming(Vec<u8>);

struct Outgoing<'device>(&'device mut VecDeque<Vec<u8>>);

impl ReceiveToken for Incoming {
  fn consume<Output, Read>(self, read: Read) -> Output
  where
    Read: FnOnce(&[u8]) -> Output,
  {
    read(&self.0)
  }
}

impl TransmitToken for Outgoing<'_> {
  fn consume<Output, Write>(self, length: u32, write: Write) -> Output
  where
    Write: FnOnce(&mut [u8]) -> Output,
  {
    let Ok(native) = console_core_number_conversion::index(length);
    let mut frame = vec![0; native.min(MAX_FRAME.len())];
    let output = write(&mut frame);
    self.0.push_back(frame);
    output
  }
}

impl Device for Ethernet<'_> {
  type ReceiveToken<'device>
    = Incoming
  where
    Self: 'device;
  type TransmitToken<'device>
    = Outgoing<'device>
  where
    Self: 'device;

  fn receive(&mut self, _observed_at: Instant) -> Option<(Incoming, Outgoing<'_>)> {
    let frame = self.incoming.pop_front()?;
    Some((Incoming(frame), Outgoing(&mut self.outgoing)))
  }

  fn transmit(&mut self, _observed_at: Instant) -> Option<Outgoing<'_>> {
    match self.transmit_capacity {
      TransmitCapacity::Available => Some(Outgoing(&mut self.outgoing)),
      TransmitCapacity::Exhausted => None,
    }
  }

  fn capabilities(&self) -> DeviceCapabilities {
    let mut capabilities = DeviceCapabilities::default();
    let Ok(limit) = console_core_number_conversion::fitted::<_, u32>(MAX_FRAME.len());
    capabilities.max_transmission_unit = limit;
    capabilities
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestFault {
  MediumMismatch,
  AddressCapacity,
  InvalidAddress,
  SocketCapacity,
  OpenListener,
  UnexpectedCloseCount,
  ClientConnect,
  ClientSend,
  ClientReceive,
  ServerReceive,
  ServerSend,
  WrongPayload,
  DidNotSettle,
  SpunWithoutTransmitCapacity,
}

struct Payload<const N: usize> {
  bytes: [u8; N],
  send_error: TestFault,
  receive_error: TestFault,
}

impl<const N: usize> Payload<N> {
  fn send(&self, socket: &mut Socket<'_>) -> Result<(), TestFault> {
    let count = socket
      .send_slice(&self.bytes)
      .map_err(|_| self.send_error)?;
    let Ok(expected) = console_core_number_conversion::fixed_index(self.bytes.len());
    let Ok(length) = Identity::<u64>::SCHEMA.equivalent(&u64::from(count), &expected);

    match length {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(self.send_error),
    }
  }

  fn receive(&self, socket: &mut Socket<'_>) -> Result<(), TestFault> {
    let mut buffer = [0; N];
    let count = socket
      .receive_slice(&mut buffer)
      .map_err(|_| self.receive_error)?;
    let Ok(end) = console_core_number_conversion::index(count);
    let received = buffer.get(..end).ok_or(TestFault::WrongPayload)?;
    let Ok(contents) = Identity::<&[u8]>::SCHEMA.equivalent(&received, &self.bytes.as_slice());

    match contents {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => Err(TestFault::WrongPayload),
    }
  }
}

impl From<TestFault> for Cause<ServiceError<TestFault>> {
  fn from(fault: TestFault) -> Self {
    Self::Fail(ServiceError::Host(fault))
  }
}

#[derive(PartialEq, Eq)]
enum Client {
  Starting,
  Connecting,
  Reading,
  Finished,
}

struct ClientApplication {
  client_state: Client,
  client_address: InternetSubnet,
  server_address: InternetEndpoint,
  client_socket: SocketHandle,
}

struct SimulatedLink<'fixture, 'peer> {
  device: Ethernet<'fixture>,
  observed_at: i64,
  server_socket: SocketHandle,
  server_device: Ethernet<'fixture>,
  server_interface: Interface,
  server_sockets: SocketSet<'peer>,
}

struct Fixture<L>(Option<L>);

impl<'fixture, L: Link<Frames = Ethernet<'fixture>, Error = TestFault>> Host for Fixture<L> {
  type Link = L;
  type Error = TestFault;

  fn open_device(&mut self) -> Result<L, TestFault> {
    self.0.take().ok_or(TestFault::DidNotSettle)
  }

  fn close_device(mut link: L) -> Result<(), TestFault> {
    match link.frames().closed {
      Some(closed) => closed.set(closed.get().within_limits_add(1)),
      None => {}
    }

    Ok(())
  }
}

impl<'fixture> Link for SimulatedLink<'fixture, '_> {
  type Frames = Ethernet<'fixture>;
  type Error = TestFault;

  fn frames(&mut self) -> &mut Self::Frames {
    &mut self.device
  }

  fn drain(&mut self) -> Result<(), TestFault> {
    self
      .server_device
      .incoming
      .append(&mut self.device.outgoing);
    Ok(())
  }

  fn wait(&mut self, signals: &WakeSignals, plan: Wait) -> Result<Observation, TestFault> {
    let device = &mut self.device;

    match (self.observed_at, &device.transmit_capacity, plan) {
      (0, _, _) | (_, TransmitCapacity::Available, _) => {}
      (_, TransmitCapacity::Exhausted, Wait::Until(None)) => {
        device.transmit_capacity = TransmitCapacity::Available;
        let Ok(()) = signals.device_ready();
      }
      (_, TransmitCapacity::Exhausted, _) => return Err(TestFault::SpunWithoutTransmitCapacity),
    }

    self.observed_at = self.observed_at.within_limits_add(20);

    match self.observed_at.cmp(&4000) {
      Ordering::Greater => return Err(TestFault::DidNotSettle),
      Ordering::Less | Ordering::Equal => {}
    }

    let Ok(observed_at) = Instant::from_millis(self.observed_at);

    self.server_device.incoming.append(&mut device.outgoing);
    let Ok(_outcome) = self
      .server_interface
      .poll(observed_at, &mut self.server_sockets)
      .run(&mut self.server_device);
    let socket = self
      .server_sockets
      .get_mut::<Socket<'_>>(self.server_socket)
      .map_err(|_missing| TestFault::SocketCapacity)?;

    let Ok(can_receive) = socket.can_receive();

    match can_receive {
      ReceiveReadiness::Ready => {
        REQUEST.receive(socket)?;
        RESPONSE.send(socket)?;

        let Ok(_outcome) = self
          .server_interface
          .poll_transmit(observed_at, &mut self.server_sockets)
          .run(&mut self.server_device);
      }
      ReceiveReadiness::NotReady => {}
    }

    match self.server_device.outgoing.pop_front() {
      Some(first) => {
        device.incoming.push_back(first);
        device.incoming.append(&mut self.server_device.outgoing);
        let Ok(()) = signals.device_ready();
      }
      None => {}
    }

    Ok(Observation::Ready(observed_at))
  }
}

impl Protocol for ClientApplication {
  type Error = TestFault;

  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, TestFault> {
    let socket = sockets
      .get_mut::<Socket<'_>>(self.client_socket)
      .map_err(|_missing| TestFault::SocketCapacity)?;

    match self.client_state {
      Client::Starting => {
        configure_address(interface, self.client_address)?;
        let Ok(context) = interface.context();
        socket
          .connect(context, self.server_address, PORT)
          .map_err(|_connect| TestFault::ClientConnect)?;
        self.client_state = Client::Connecting;
      }
      Client::Connecting => {
        let Ok(can_send) = socket.can_send();

        match can_send {
          SendReadiness::Ready => {}
          SendReadiness::NotReady => return Ok(ApplicationWork::Drained),
        }

        REQUEST.send(socket)?;
        self.client_state = Client::Reading;
      }
      Client::Reading => {
        let Ok(can_receive) = socket.can_receive();

        match can_receive {
          ReceiveReadiness::Ready => {}
          ReceiveReadiness::NotReady => return Ok(ApplicationWork::Drained),
        }

        RESPONSE.receive(socket)?;
        let Ok(()) = socket.close();
        self.client_state = Client::Finished;
        return Ok(ApplicationWork::MorePending);
      }
      Client::Finished => return Ok(ApplicationWork::Finished),
    }

    Ok(ApplicationWork::Drained)
  }
}

fn configure_address(interface: &mut Interface, subnet: InternetSubnet) -> Result<(), TestFault> {
  let configured = Cell::new(Err(TestFault::AddressCapacity));
  interface
    .update_internet_addresses(|addresses| {
      configured.set(
        addresses
          .try_push(subnet)
          .map_err(|_full| TestFault::AddressCapacity),
      );
    })
    .map_err(|_invalid| TestFault::InvalidAddress)?;

  configured.into_inner()
}

fn server_interface(
  device: &mut Ethernet<'_>,
  server: InternetAddress,
  prefix: u8,
) -> Result<Interface, TestFault> {
  let Ok(mut configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 2,
  ])));
  configuration.random_seed = 191;
  let mut interface = Interface::new(configuration, Instant::ZERO)
    .run(device)
    .map_err(|_mismatch| TestFault::MediumMismatch)?;
  let Ok(subnet) = InternetSubnet::new(server, prefix);
  configure_address(&mut interface, subnet)?;

  Ok(interface)
}

fn exchange(
  client: InternetAddress,
  server: InternetAddress,
  prefix: u8,
) -> Result<(), Cause<ServiceError<TestFault>>> {
  let closed = Cell::new(0);
  let signals = WakeSignals::default();
  let mut client_receive = [0; 128];
  let mut client_transmit = [0; 128];
  let mut server_receive = [0; 128];
  let mut server_transmit = [0; 128];
  let mut client_storage = [SocketStorage::EMPTY];
  let mut server_storage = [SocketStorage::EMPTY];
  let Ok(mut client_sockets) = SocketSet::new(&mut client_storage);
  let Ok(mut server_sockets) = SocketSet::new(&mut server_storage);
  let Ok(client_input) = SocketBuffer::new(&mut client_receive);
  let Ok(client_output) = SocketBuffer::new(&mut client_transmit);
  let Ok(socket) = Socket::new(client_input, client_output);
  let client_socket = client_sockets
    .try_add(socket)
    .map_err(|_client| TestFault::SocketCapacity)?;
  let Ok(server_input) = SocketBuffer::new(&mut server_receive);
  let Ok(server_output) = SocketBuffer::new(&mut server_transmit);
  let Ok(mut listener) = Socket::new(server_input, server_output);
  listener
    .listen(SERVER_PORT)
    .map_err(|_listen| TestFault::OpenListener)?;
  let server_socket = server_sockets
    .try_add(listener)
    .map_err(|_server| TestFault::SocketCapacity)?;
  let mut server_device = Ethernet::default();
  let server_interface = server_interface(&mut server_device, server, prefix)?;
  let Ok(client_address) = InternetSubnet::new(client, prefix);
  let Ok(server_address) = InternetEndpoint::new(server, SERVER_PORT);
  let mut application = ClientApplication {
    client_state: Client::Starting,
    client_address,
    server_address,
    client_socket,
  };
  let mut host = Fixture(Some(SimulatedLink {
    device: Ethernet {
      closed: Some(&closed),
      transmit_capacity: TransmitCapacity::Exhausted,
      ..Ethernet::default()
    },
    observed_at: 0,
    server_socket,
    server_device,
    server_interface,
    server_sockets,
  }));
  let Ok(mut configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  configuration.random_seed = 179;
  let service = serve(&signals, configuration, client_sockets, &mut application);
  let stopped = service.run(&mut host)?;
  (stopped == ServiceStop::Drained)
    .then_some(())
    .ok_or(TestFault::DidNotSettle)?;
  (application.client_state == Client::Finished)
    .then_some(())
    .ok_or(TestFault::DidNotSettle)?;

  (closed.get() == 1)
    .then_some(())
    .ok_or_else(|| Cause::from(TestFault::UnexpectedCloseCount))
}

#[test]
fn a_service_exchanges_stream_data_over_ethernet_for_both_internet_protocol_versions()
-> Result<(), Cause<ServiceError<TestFault>>> {
  let Ok(v4) = InternetAddress::v4([192, 0, 2, 1]);
  let Ok(internet_address_v4) = InternetAddress::v4([192, 0, 2, 2]);
  exchange(v4, internet_address_v4, 24)?;
  let Ok(v6) = InternetAddress::v6([0xfe80, 0, 0, 0, 0, 0, 0, 1]);
  let Ok(internet_address_v6) = InternetAddress::v6([0xfe80, 0, 0, 0, 0, 0, 0, 2]);

  exchange(v6, internet_address_v6, 64)
}

struct ReversingClock<'fixture> {
  device: Ethernet<'fixture>,
  time: &'fixture Cell<i64>,
}

impl<'fixture> Link for ReversingClock<'fixture> {
  type Frames = Ethernet<'fixture>;
  type Error = TestFault;

  fn frames(&mut self) -> &mut Self::Frames {
    &mut self.device
  }

  fn drain(&mut self) -> Result<(), TestFault> {
    Err(TestFault::DidNotSettle)
  }

  fn wait(&mut self, _signals: &WakeSignals, _plan: Wait) -> Result<Observation, Self::Error> {
    let now = self.time.get();
    self.time.set(now.within_limits_subtract(1));
    let Ok(instant) = Instant::from_millis(now);

    Ok(Observation::Ready(instant))
  }
}

struct Worker(ApplicationWork);

impl Protocol for Worker {
  type Error = TestFault;

  fn process_application_work(
    &mut self,
    _: &mut Interface,
    _: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Error> {
    Ok(self.0)
  }
}

#[test]
fn a_reversing_clock_stops_the_service_and_releases_the_device() {
  let closed = Cell::new(0);
  let time = Cell::new(20);
  let mut host = Fixture(Some(ReversingClock {
    device: Ethernet {
      closed: Some(&closed),
      ..Ethernet::default()
    },
    time: &time,
  }));
  let mut worker = Worker(ApplicationWork::Drained);
  let mut storage = [];
  let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  let signals = WakeSignals::default();
  let Ok(socket_set) = SocketSet::new(&mut storage);
  let service = serve(&signals, configuration, socket_set, &mut worker);
  assert_eq!(closed.get(), 0);
  let result = service.run(&mut host);
  assert!(matches!(
    result,
    Err(Cause::Fail(ServiceError::ClockMovedBackward))
  ));
  assert_eq!(closed.get(), 1);
}

#[test]
fn a_medium_mismatch_releases_the_device_before_the_first_wait() {
  let closed = Cell::new(0);
  let time = Cell::new(20);
  let mut host = Fixture(Some(ReversingClock {
    device: Ethernet {
      closed: Some(&closed),
      ..Ethernet::default()
    },
    time: &time,
  }));
  let mut worker = Worker(ApplicationWork::Drained);
  let signals = WakeSignals::default();
  let Ok(configuration) = Configuration::new(HardwareAddress::Internet);
  let mut storage = [];
  let Ok(sockets) = SocketSet::new(&mut storage);
  let result = serve(&signals, configuration, sockets, &mut worker).run(&mut host);
  assert!(matches!(
    result,
    Err(Cause::Fail(ServiceError::MediumMismatch))
  ));
  assert_eq!(time.get(), 20);
  assert_eq!(closed.get(), 1);
}

#[test]
fn a_failed_final_drain_reports_failure_and_releases_the_link_exactly_once() {
  let closed = Cell::new(0);
  let time = Cell::new(20);
  let mut host = Fixture(Some(ReversingClock {
    device: Ethernet {
      closed: Some(&closed),
      ..Ethernet::default()
    },
    time: &time,
  }));
  let mut worker = Worker(ApplicationWork::Finished);
  let mut storage = [];
  let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  let signals = WakeSignals::default();
  let Ok(socket_set) = SocketSet::new(&mut storage);
  let result = serve(&signals, configuration, socket_set, &mut worker).run(&mut host);
  assert!(matches!(
    result,
    Err(Cause::Fail(ServiceError::Host(TestFault::DidNotSettle)))
  ));
  assert_eq!(time.get(), 19);
  assert_eq!(closed.get(), 1);
}
