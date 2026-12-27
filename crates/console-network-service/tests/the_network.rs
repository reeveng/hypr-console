use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::VecDeque;

use console_core_effect::Cause;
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
  ApplicationWork, Host, Observation, ServiceError, Wait, WakeSignals, serve,
};

const REQUEST: &[u8] = b"legion";
const RESPONSE: &[u8] = b"console";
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

#[derive(Debug, PartialEq, Eq)]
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

struct SimulatedHost<'fixture, 'peer> {
  closed: &'fixture Cell<u32>,
  observed_at: i64,
  client_state: Client,
  client_address: InternetSubnet,
  server_address: InternetEndpoint,
  client_socket: SocketHandle,
  server_socket: SocketHandle,
  server_device: Ethernet<'fixture>,
  server_interface: Interface,
  server_sockets: SocketSet<'peer>,
}

impl<'fixture> Host for SimulatedHost<'fixture, '_> {
  type NetworkDevice = Ethernet<'fixture>;
  type Error = TestFault;

  fn open_device(&mut self) -> Result<Self::NetworkDevice, TestFault> {
    Ok(Ethernet {
      closed: Some(self.closed),
      transmit_capacity: TransmitCapacity::Exhausted,
      ..Ethernet::default()
    })
  }

  fn close_device(device: Self::NetworkDevice) -> Result<(), TestFault> {
    match device.closed {
      Some(closed) => {
        closed.set(closed.get().within_limits_add(1));
      }
      None => {}
    }

    Ok(())
  }

  fn wait(
    &mut self,
    device: &mut Self::NetworkDevice,
    signals: &WakeSignals,
    plan: Wait,
  ) -> Result<Observation, TestFault> {
    match self.client_state {
      Client::Finished => return Ok(Observation::Shutdown),
      Client::Starting | Client::Connecting | Client::Reading => {}
    }

    match (&self.client_state, &device.transmit_capacity, plan) {
      (Client::Connecting, TransmitCapacity::Exhausted, Wait::Until(None)) => {
        device.transmit_capacity = TransmitCapacity::Available;
        let Ok(()) = signals.device_ready();
      }
      (Client::Connecting, TransmitCapacity::Exhausted, _) => {
        return Err(TestFault::SpunWithoutTransmitCapacity);
      }
      _ => {}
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
        let mut received = [0; REQUEST.len()];
        let complete_request = socket
          .receive_slice(&mut received)
          .map(|length| {
            let Ok(count) = console_core_number_conversion::index(length);
            count == REQUEST.len()
          })
          .map_err(|_receive| TestFault::ServerReceive)?;

        (complete_request && received == REQUEST)
          .then_some(())
          .ok_or(TestFault::WrongPayload)?;

        let complete_response = socket
          .send_slice(RESPONSE)
          .map(|length| {
            let Ok(count) = console_core_number_conversion::index(length);
            count == RESPONSE.len()
          })
          .map_err(|_send| TestFault::ServerSend)?;

        complete_response
          .then_some(())
          .ok_or(TestFault::ServerSend)?;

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

        let complete_request = socket
          .send_slice(REQUEST)
          .map(|length| {
            let Ok(count) = console_core_number_conversion::index(length);
            count == REQUEST.len()
          })
          .map_err(|_send| TestFault::ClientSend)?;

        complete_request
          .then_some(())
          .ok_or(TestFault::ClientSend)?;

        self.client_state = Client::Reading;
      }
      Client::Reading => {
        let Ok(can_receive) = socket.can_receive();

        match can_receive {
          ReceiveReadiness::Ready => {}
          ReceiveReadiness::NotReady => return Ok(ApplicationWork::Drained),
        }

        let mut received = [0; RESPONSE.len()];
        let complete_response = socket
          .receive_slice(&mut received)
          .map(|length| {
            let Ok(count) = console_core_number_conversion::index(length);
            count == RESPONSE.len()
          })
          .map_err(|_receive| TestFault::ClientReceive)?;

        (complete_response && received == RESPONSE)
          .then_some(())
          .ok_or(TestFault::WrongPayload)?;

        let Ok(()) = socket.close();
        self.client_state = Client::Finished;
      }
      Client::Finished => {}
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
  let mut host = SimulatedHost {
    closed: &closed,
    observed_at: 0,
    client_state: Client::Starting,
    client_address,
    server_address,
    client_socket,
    server_socket,
    server_device,
    server_interface,
    server_sockets,
  };
  let Ok(mut configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  configuration.random_seed = 179;
  let service = serve(&signals, configuration, client_sockets);
  service.run(&mut host)?;
  (host.client_state == Client::Finished)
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
  closed: &'fixture Cell<u32>,
  time: i64,
}

impl<'fixture> Host for ReversingClock<'fixture> {
  type NetworkDevice = Ethernet<'fixture>;
  type Error = TestFault;

  fn open_device(&mut self) -> Result<Self::NetworkDevice, Self::Error> {
    Ok(Ethernet {
      closed: Some(self.closed),
      ..Ethernet::default()
    })
  }

  fn close_device(device: Self::NetworkDevice) -> Result<(), Self::Error> {
    match device.closed {
      Some(closed) => {
        closed.set(closed.get().within_limits_add(1));
      }
      None => {}
    }

    Ok(())
  }

  fn wait(
    &mut self,
    _device: &mut Self::NetworkDevice,
    _signals: &WakeSignals,
    _plan: Wait,
  ) -> Result<Observation, Self::Error> {
    let now = self.time;
    self.time = self.time.within_limits_subtract(1);
    let Ok(instant) = Instant::from_millis(now);

    Ok(Observation::Ready(instant))
  }

  fn process_application_work(
    &mut self,
    _: &mut Interface,
    _: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Error> {
    Ok(ApplicationWork::Drained)
  }
}

#[test]
fn a_reversing_clock_stops_the_service_and_releases_the_device() {
  let closed = Cell::new(0);
  let mut host = ReversingClock {
    closed: &closed,
    time: 20,
  };
  let mut storage = [];
  let Ok(configuration) = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  let signals = WakeSignals::default();
  let Ok(socket_set) = SocketSet::new(&mut storage);
  let service = serve(&signals, configuration, socket_set);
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
  let mut host = ReversingClock {
    closed: &closed,
    time: 20,
  };
  let signals = WakeSignals::default();
  let Ok(configuration) = Configuration::new(HardwareAddress::Internet);
  let mut storage = [];
  let Ok(sockets) = SocketSet::new(&mut storage);
  let result = serve(&signals, configuration, sockets).run(&mut host);
  assert!(matches!(
    result,
    Err(Cause::Fail(ServiceError::MediumMismatch))
  ));
  assert_eq!(host.time, 20);
  assert_eq!(closed.get(), 1);
}
