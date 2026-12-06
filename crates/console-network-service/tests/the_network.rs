use std::cell::Cell;
use std::collections::VecDeque;

use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_effect::Cause;
use console_core_effect::portable::Effect;
use console_core_networking::device::{Device, DeviceCapabilities, ReceiveToken, TransmitToken};
use console_core_networking::interface::{
  Configuration, Interface, SocketHandle, SocketSet, SocketStorage,
};
use console_core_networking::socket::transmission_control_protocol::{Socket, SocketBuffer};
use console_core_networking::time::Instant;
use console_core_networking::wire::{
  EthernetAddress, HardwareAddress, InternetAddress, InternetEndpoint, InternetSubnet,
};
use console_network_service::{
  ApplicationWork, Fault, Host, Observation, Wait, WakeSignals, serve,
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
  fn consume<Output, Write>(self, length: NativeSize, write: Write) -> Output
  where
    Write: FnOnce(&mut [u8]) -> Output,
  {
    let mut frame = vec![0; length.min(MAX_FRAME.len())];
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
    capabilities.max_transmission_unit = MAX_FRAME.len();
    capabilities
  }
}

#[derive(Debug, PartialEq, Eq)]
enum TestFault {
  AddressCapacity,
  SocketCapacity,
  Listen,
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

impl From<TestFault> for Cause<Fault<TestFault>> {
  fn from(fault: TestFault) -> Self {
    Self::Fail(Fault::Host(fault))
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
  type Fault = TestFault;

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
        closed.set(closed.get().saturating_add(1));
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn wait(
    &mut self,
    device: &mut Self::NetworkDevice,
    signals: &WakeSignals,
    plan: Wait,
  ) -> Result<Observation, TestFault> {
    match { ::core::primitive::bool::then_some(self.client_state == Client::Finished, ()) } {
      ::core::option::Option::Some(()) => {
        return Ok(Observation::Shutdown);
      }
      ::core::option::Option::None => {}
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

    self.observed_at = self.observed_at.saturating_add(20);

    match {
      let _explicit_ordering = ::core::cmp::Ord::cmp(
        &::core::convert::identity(self.observed_at),
        &::core::convert::identity(4000),
      );
      _explicit_ordering
    } {
      ::core::cmp::Ordering::Greater => {
        return Err(TestFault::DidNotSettle);
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {}
    }

    let observed_at = Instant::from_millis(self.observed_at);

    self.server_device.incoming.append(&mut device.outgoing);
    let _outcome = self.server_interface.poll(
      observed_at,
      &mut self.server_device,
      &mut self.server_sockets,
    );
    let socket = self
      .server_sockets
      .get_mut::<Socket<'_>>(self.server_socket);

    match { ::core::primitive::bool::then_some(socket.can_receive(), ()) } {
      ::core::option::Option::Some(()) => {
        let mut received = [0; REQUEST.len()];
        let complete_request = socket
          .receive_slice(&mut received)
          .map(|length| length == REQUEST.len())
          .map_err(|_receive| TestFault::ServerReceive)?;

        (complete_request && received == REQUEST)
          .then_some(())
          .ok_or(TestFault::WrongPayload)?;

        let complete_response = socket
          .send_slice(RESPONSE)
          .map(|length| length == RESPONSE.len())
          .map_err(|_send| TestFault::ServerSend)?;

        complete_response
          .then_some(())
          .ok_or(TestFault::ServerSend)?;

        let _outcome = self.server_interface.poll_transmit(
          observed_at,
          &mut self.server_device,
          &mut self.server_sockets,
        );
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(!self.server_device.outgoing.is_empty(), ()) } {
      ::core::option::Option::Some(()) => {
        device.incoming.append(&mut self.server_device.outgoing);
        let Ok(()) = signals.device_ready();
      }
      ::core::option::Option::None => {}
    }

    Ok(Observation::Ready(observed_at))
  }

  fn process_application_work(
    &mut self,
    interface: &mut Interface,
    sockets: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, TestFault> {
    let socket = sockets.get_mut::<Socket<'_>>(self.client_socket);

    match self.client_state {
      Client::Starting => {
        let address = self.client_address;
        let configured = Cell::new(Err(TestFault::AddressCapacity));
        interface.update_internet_addresses(|addresses| {
          configured.set(
            addresses
              .try_push(address)
              .map_err(|_address| TestFault::AddressCapacity),
          );
        });
        configured.into_inner()?;
        socket
          .connect(interface.context(), self.server_address, PORT)
          .map_err(|_connect| TestFault::ClientConnect)?;
        self.client_state = Client::Connecting;
      }
      Client::Connecting => {
        match socket.can_send().then_some(()) {
          Some(()) => {}
          None => return Ok(ApplicationWork::Drained),
        }

        let complete_request = socket
          .send_slice(REQUEST)
          .map(|length| length == REQUEST.len())
          .map_err(|_send| TestFault::ClientSend)?;

        complete_request
          .then_some(())
          .ok_or(TestFault::ClientSend)?;

        self.client_state = Client::Reading;
      }
      Client::Reading => {
        match socket.can_receive().then_some(()) {
          Some(()) => {}
          None => return Ok(ApplicationWork::Drained),
        }

        let mut received = [0; RESPONSE.len()];
        let complete_response = socket
          .receive_slice(&mut received)
          .map(|length| length == RESPONSE.len())
          .map_err(|_receive| TestFault::ClientReceive)?;

        (complete_response && received == RESPONSE)
          .then_some(())
          .ok_or(TestFault::WrongPayload)?;

        socket.close();
        self.client_state = Client::Finished;
      }
      Client::Finished => {}
    }

    Ok(ApplicationWork::Drained)
  }
}

fn exchange(
  client: InternetAddress,
  server: InternetAddress,
  prefix: u8,
) -> Result<(), Cause<Fault<TestFault>>> {
  let closed = Cell::new(0);
  let signals = WakeSignals::default();
  let mut client_receive = [0; 128];
  let mut client_transmit = [0; 128];
  let mut server_receive = [0; 128];
  let mut server_transmit = [0; 128];
  let mut client_storage = [SocketStorage::EMPTY];
  let mut server_storage = [SocketStorage::EMPTY];
  let mut client_sockets = SocketSet::new(&mut client_storage);
  let mut server_sockets = SocketSet::new(&mut server_storage);
  let client_socket = client_sockets
    .try_add(Socket::new(
      SocketBuffer::new(&mut client_receive),
      SocketBuffer::new(&mut client_transmit),
    ))
    .map_err(|_client| TestFault::SocketCapacity)?;
  let mut listener = Socket::new(
    SocketBuffer::new(&mut server_receive),
    SocketBuffer::new(&mut server_transmit),
  );
  listener
    .listen(SERVER_PORT)
    .map_err(|_listen| TestFault::Listen)?;
  let server_socket = server_sockets
    .try_add(listener)
    .map_err(|_server| TestFault::SocketCapacity)?;
  let mut server_device = Ethernet::default();
  let mut server_configuration =
    Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
      2, 0, 0, 0, 0, 2,
    ])));
  server_configuration.random_seed = 191;
  let mut server_interface =
    Interface::new(server_configuration, &mut server_device, Instant::ZERO);
  let configured = Cell::new(Err(TestFault::AddressCapacity));
  server_interface.update_internet_addresses(|addresses| {
    configured.set(
      addresses
        .try_push(InternetSubnet::new(server, prefix))
        .map_err(|_address| TestFault::AddressCapacity),
    );
  });
  configured.into_inner()?;
  let mut host = SimulatedHost {
    closed: &closed,
    observed_at: 0,
    client_state: Client::Starting,
    client_address: InternetSubnet::new(client, prefix),
    server_address: InternetEndpoint::new(server, SERVER_PORT),
    client_socket,
    server_socket,
    server_device,
    server_interface,
    server_sockets,
  };
  let mut configuration = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  configuration.random_seed = 179;
  serve(&signals, configuration, client_sockets).run(&mut host)?;
  (host.client_state == Client::Finished)
    .then_some(())
    .ok_or(TestFault::DidNotSettle)?;

  (closed.get() == 1)
    .then_some(())
    .ok_or_else(|| Cause::from(TestFault::UnexpectedCloseCount))
}

#[test]
fn a_service_exchanges_stream_data_over_ethernet_for_both_internet_protocol_versions()
-> Result<(), Cause<Fault<TestFault>>> {
  exchange(
    InternetAddress::v4(192, 0, 2, 1),
    InternetAddress::v4(192, 0, 2, 2),
    24,
  )?;
  exchange(
    InternetAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1),
    InternetAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 2),
    64,
  )
}

struct ReversingClock<'fixture> {
  closed: &'fixture Cell<u32>,
  time: i64,
}

impl<'fixture> Host for ReversingClock<'fixture> {
  type NetworkDevice = Ethernet<'fixture>;
  type Fault = TestFault;

  fn open_device(&mut self) -> Result<Self::NetworkDevice, Self::Fault> {
    Ok(Ethernet {
      closed: Some(self.closed),
      ..Ethernet::default()
    })
  }

  fn close_device(device: Self::NetworkDevice) -> Result<(), Self::Fault> {
    match device.closed {
      Some(closed) => {
        closed.set(closed.get().saturating_add(1));
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  fn wait(
    &mut self,
    _device: &mut Self::NetworkDevice,
    _signals: &WakeSignals,
    _plan: Wait,
  ) -> Result<Observation, Self::Fault> {
    let now = self.time;
    self.time = self.time.saturating_sub(1);
    Ok(Observation::Ready(Instant::from_millis(now)))
  }

  fn process_application_work(
    &mut self,
    _: &mut Interface,
    _: &mut SocketSet<'_>,
  ) -> Result<ApplicationWork, Self::Fault> {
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
  let configuration = Configuration::new(HardwareAddress::Ethernet(EthernetAddress([
    2, 0, 0, 0, 0, 1,
  ])));
  let signals = WakeSignals::default();
  let service = serve(&signals, configuration, SocketSet::new(&mut storage));
  assert_eq!(closed.get(), 0);
  let result = service.run(&mut host);
  assert!(matches!(
    result,
    Err(Cause::Fail(Fault::ClockMovedBackward))
  ));
  assert_eq!(closed.get(), 1);
}
