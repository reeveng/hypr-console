#[cfg(test)]
mod tests;

mod ethernet;

mod internet_protocol_version_4;
mod internet_protocol_version_6;

mod transmission_control_protocol;
mod user_datagram_protocol;

use super::packet::*;

use console_core_fixed_capacity_vectors::FixedVec;
use core::result::Result;

use super::neighbor::{Answer as NeighborAnswer, Cache as NeighborCache};
use super::socket_set::SocketSet;
use crate::capacity::INTERFACE_ADDRESS_CAPACITY;
use crate::device::DevicePacketMetadata;
use crate::device::{
  ChecksumCapabilities, Device, DeviceCapabilities, Medium, ReceiveToken, TransmitToken,
};
use crate::interface::Routes;
use crate::random::Random;
use crate::socket::*;
use crate::time::{Duration, Instant};

use crate::wire::*;

macro_rules! check {
  ($e:expr) => {
    match $e {
      Ok(x) => x,
      Err(_) => {
        net_trace!(concat!("interface: malformed ", stringify!($e)));
        return Default::default();
      }
    }
  };
}
use check;

/// Result returned by [`Interface::poll`].
///
/// This contains information on whether socket states might have changed.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SocketPollOutcome {
  /// Socket state is guaranteed to not have changed.
  None,
  /// You should check the state of sockets again for received data or completion of operations.
  SocketStateChanged,
  /// The device must make a transmit buffer available before polling again.
  TransmitBufferUnavailable,
}

/// Result returned by [`Interface::poll_receive`].
///
/// This contains information on whether a packet was processed or not,
/// and whether it might've affected socket states.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ReceivePollOutcome {
  /// No packet was processed. You don't need to call [`Interface::poll_receive`]
  /// again, until more packets arrive.
  ///
  /// Socket state is guaranteed to not have changed.
  None,
  /// A packet was processed.
  ///
  /// There may be more packets in the device's RX queue, so you should call [`Interface::poll_receive`] again.
  ///
  /// Socket state is guaranteed to not have changed.
  PacketProcessed,
  /// A packet was processed, which might have caused socket state to change.
  ///
  /// There may be more packets in the device's RX queue, so you should call [`Interface::poll_receive`] again.
  ///
  /// You should check the state of sockets again for received data or completion of operations.
  SocketStateChanged,
}

/// A  network interface.
///
/// The network interface logically owns a number of other data structures; to avoid
/// a dependency on heap allocation, it instead owns a `BorrowMut<[T]>`, which can be
/// a `&mut [T]`, or `Vec<T>` if a heap is available.
pub struct Interface {
  pub(crate) inner: InterfaceInner,
}

/// The device independent part of an Ethernet network interface.
///
/// Separating the device from the data required for processing and dispatching makes
/// it possible to borrow them independently. For example, the tx and rx tokens borrow
/// the `device` mutably until they're used, which makes it impossible to call other
/// methods on the `Interface` in this time (since its `device` field is borrowed
/// exclusively). However, it is still possible to call methods on its `inner` field.
pub struct InterfaceInner {
  caps: DeviceCapabilities,
  now: Instant,
  random: Random,

  neighbor_cache: NeighborCache,
  hardware_address: HardwareAddress,
  internet_addresses: FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>,
  any_ip: bool,
  routes: Routes,
}

/// Configuration structure used for creating a network interface.
#[non_exhaustive]
pub struct Configuration {
  /// Random seed.
  ///
  /// It is strongly recommended that the random seed is different on each boot,
  /// to avoid problems with TCP port/sequence collisions.
  ///
  /// The seed doesn't have to be cryptographically secure.
  pub random_seed: u64,

  /// Set the Hardware address the interface will use.
  ///
  /// # Panics
  /// Creating the interface panics if the address is not unicast.
  pub hardware_address: HardwareAddress,
}

impl Configuration {
  #[must_use]
  pub fn new(hardware_address: HardwareAddress) -> Self {
    Configuration {
      random_seed: 0,
      hardware_address,
    }
  }
}

impl Interface {
  /// Create a network interface using the previously provided configuration.
  ///
  /// # Panics
  /// This function panics if the [`Configuration::hardware_address`] does not match
  /// the medium of the device.
  pub fn new(
    configuration: Configuration,
    device: &mut (impl Device + ?Sized),
    now: Instant,
  ) -> Self {
    let caps = device.capabilities();
    assert_eq!(
      configuration.hardware_address.medium(),
      caps.medium,
      "The hardware address does not match the medium of the interface."
    );

    let random = Random::new(configuration.random_seed);

    Interface {
      inner: InterfaceInner {
        now,
        caps,
        hardware_address: configuration.hardware_address,
        internet_addresses: FixedVec::new(),
        any_ip: false,
        routes: Routes::new(),
        neighbor_cache: NeighborCache::new(),
        random,
      },
    }
  }

  /// Get the socket context.
  ///
  /// The context is needed for some socket methods.
  pub fn context(&mut self) -> &mut InterfaceInner {
    &mut self.inner
  }

  /// Get the HardwareAddress address of the interface.
  ///
  /// # Panics
  /// This function panics if the medium is not Ethernet or Ieee802154.
  #[must_use]
  pub fn hardware_address(&self) -> HardwareAddress {
    assert!(self.inner.caps.medium == Medium::Ethernet);

    self.inner.hardware_address
  }

  /// Set the HardwareAddress address of the interface.
  ///
  /// # Panics
  /// This function panics if the address is not unicast, and if the medium is not Ethernet or
  /// Ieee802154.
  pub fn set_hardware_address(&mut self, addr: HardwareAddress) {
    assert!(self.inner.caps.medium == Medium::Ethernet);

    InterfaceInner::check_hardware_addr(&addr);
    self.inner.hardware_address = addr;
  }

  /// Get the IP addresses of the interface.
  #[must_use]
  pub fn internet_addresses(&self) -> &[InternetSubnet] {
    self.inner.internet_addresses.as_slice()
  }

  /// Get the first IPv4 address if present.
  #[must_use]
  pub fn version_4_address(&self) -> Option<InternetProtocolVersion4Address> {
    self.inner.version_4_address()
  }

  /// Get the first IPv6 address if present.
  #[must_use]
  pub fn version_6_address(&self) -> Option<InternetProtocolVersion6Address> {
    self.inner.version_6_address()
  }

  /// Get an address from the interface that could be used as source address.
  /// For IPv4, this function tries to find a registered IPv4 address in the same
  /// subnet as the destination, falling back to the first IPv4 address if none is
  /// found. For IPv6, the selection is based on RFC6724.
  #[must_use]
  pub fn get_source_address(&self, dst_addr: &InternetAddress) -> Option<InternetAddress> {
    self.inner.get_source_address(dst_addr)
  }

  /// Get an IPv4 source address based on a destination address. This function tries
  /// to find the first IPv4 address from the interface that is in the same subnet as
  /// the destination address. If no such address is found, the first IPv4 address
  /// from the interface is returned.
  #[must_use]
  pub fn get_version_4_source_address(
    &self,
    dst_addr: &InternetProtocolVersion4Address,
  ) -> Option<InternetProtocolVersion4Address> {
    self.inner.get_version_4_source_address(dst_addr)
  }

  /// Get an address from the interface that could be used as source address. The selection is
  /// based on RFC6724.
  #[must_use]
  pub fn get_version_6_source_address(
    &self,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> InternetProtocolVersion6Address {
    self.inner.get_version_6_source_address(dst_addr)
  }

  /// Update the IP addresses of the interface.
  ///
  /// # Panics
  /// This function panics if any of the addresses are not unicast.
  pub fn update_internet_addresses<
    F: FnOnce(&mut FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>),
  >(
    &mut self,
    f: F,
  ) {
    f(&mut self.inner.internet_addresses);
    InterfaceInner::flush_neighbor_cache(&mut self.inner);
    InterfaceInner::check_ip_addrs(&self.inner.internet_addresses);
  }

  /// Check whether the interface has the given IP address assigned.
  #[must_use]
  pub fn has_internet_address<T: Into<InternetAddress>>(&self, addr: T) -> bool {
    self.inner.has_internet_address(addr)
  }

  #[must_use]
  pub fn routes(&self) -> &Routes {
    &self.inner.routes
  }

  pub fn routes_mut(&mut self) -> &mut Routes {
    &mut self.inner.routes
  }

  /// Enable or disable the AnyIP capability.
  ///
  /// AnyIP allowins packets to be received
  /// locally on IP addresses other than the interface's configured [`internet_addresses`](Self::internet_addresses).
  /// When AnyIP is enabled and a route prefix in [`routes`](Self::routes) specifies one of
  /// the interface's [`internet_addresses`](Self::internet_addresses) as its gateway, the interface will accept
  /// packets addressed to that prefix.
  pub fn set_any_ip(&mut self, any_ip: bool) {
    self.inner.any_ip = any_ip;
  }

  /// Get whether AnyIP is enabled.
  ///
  /// See [`set_any_ip`](Self::set_any_ip) for details on AnyIP
  #[must_use]
  pub fn any_ip(&self) -> bool {
    self.inner.any_ip
  }

  /// Transmit packets queued in the sockets, and receive packets queued
  /// in the device.
  ///
  /// This function returns a value indicating whether the state of any socket
  /// might have changed.
  ///
  /// ## DoS warning
  ///
  /// This function processes all packets in the device's queue. This can
  /// be an unbounded amount of work if packets arrive faster than they're
  /// processed.
  ///
  /// If this is a concern for your application (i.e. your environment doesn't
  /// have preemptive scheduling, or `poll()` is called from a main loop where
  /// other important things are processed), you may use the lower-level methods
  /// [`poll_transmit()`](Self::poll_transmit), [`poll_maintenance()`](Self::poll_maintenance)
  /// and [`poll_receive()`](Self::poll_receive).
  /// This allows you to insert yields or process other events between processing
  /// individual ingress packets.
  pub fn poll(
    &mut self,
    timestamp: Instant,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> SocketPollOutcome {
    self.inner.now = timestamp;

    let mut res = SocketPollOutcome::None;

    self.poll_maintenance(timestamp);

    loop {
      match self.socket_ingress(device, sockets) {
        ReceivePollOutcome::None => break,
        ReceivePollOutcome::PacketProcessed => {}
        ReceivePollOutcome::SocketStateChanged => res = SocketPollOutcome::SocketStateChanged,
      }
    }

    loop {
      match self.poll_transmit(timestamp, device, sockets) {
        SocketPollOutcome::None => break,
        SocketPollOutcome::SocketStateChanged => res = SocketPollOutcome::SocketStateChanged,
        SocketPollOutcome::TransmitBufferUnavailable => {
          return SocketPollOutcome::TransmitBufferUnavailable;
        }
      }
    }

    res
  }

  /// Transmit packets queued in the sockets.
  ///
  /// This function returns a value indicating whether the state of any socket
  /// might have changed.
  ///
  /// This is guaranteed to always perform a bounded amount of work.
  pub fn poll_transmit(
    &mut self,
    timestamp: Instant,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> SocketPollOutcome {
    self.inner.now = timestamp;

    self.socket_egress(device, sockets)
  }

  /// Process one incoming packet queued in the device.
  ///
  /// Returns a value indicating:
  /// - whether a packet was processed, in which case you have to call this method again in case there's more packets queued.
  /// - whether the state of any socket might have changed.
  ///
  /// Since it processes at most one packet, this is guaranteed to always perform a bounded amount of work.
  pub fn poll_receive(
    &mut self,
    timestamp: Instant,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> ReceivePollOutcome {
    self.inner.now = timestamp;

    self.socket_ingress(device, sockets)
  }

  /// Maintain stateful processing on the device.
  ///
  /// This is guaranteed to always perform a bounded amount of work.
  pub fn poll_maintenance(&mut self, timestamp: Instant) {
    self.inner.now = timestamp;
  }

  /// Return a _soft deadline_ for calling [poll] the next time.
  /// The [Instant] returned is the time at which you should call [poll] next.
  /// It is harmless (but wastes energy) to call it before the [Instant], and
  /// potentially harmful (impacting quality of service) to call it after the
  /// [Instant]
  ///
  /// [poll]: #method.poll
  /// [Instant]: struct.Instant.html
  pub fn poll_at(&mut self, timestamp: Instant, sockets: &SocketSet<'_>) -> Option<Instant> {
    self.inner.now = timestamp;

    #[allow(unused_mut)]
    let mut res = sockets
      .items()
      .filter_map(|item| {
        let socket_poll_at = item.socket.poll_at(&mut self.inner);

        match item.meta.poll_at(
          socket_poll_at,
          |ip_addr| self.inner.has_neighbor(&ip_addr),
          timestamp,
        ) {
          PollAt::Ingress => None,
          PollAt::Time(instant) => Some(instant),
          PollAt::Now => Some(Instant::from_millis(0)),
        }
      })
      .min();

    res
  }

  /// Return an _advisory wait time_ for calling [poll] the next time.
  /// The [Duration] returned is the time left to wait before calling [poll] next.
  /// It is harmless (but wastes energy) to call it before the [Duration] has passed,
  /// and potentially harmful (impacting quality of service) to call it after the
  /// [Duration] has passed.
  ///
  /// [poll]: #method.poll
  /// [Duration]: struct.Duration.html
  pub fn poll_delay(&mut self, timestamp: Instant, sockets: &SocketSet<'_>) -> Option<Duration> {
    match self.poll_at(timestamp, sockets) {
      Some(poll_at) if timestamp < poll_at => Some(poll_at - timestamp),
      Some(_) => Some(Duration::from_millis(0)),
      ::core::option::Option::None => None,
    }
  }

  fn socket_ingress(
    &mut self,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> ReceivePollOutcome {
    let (rx_token, tx_token) = {
      let optional_rx_token = device.receive(self.inner.now);

      match optional_rx_token {
        Some((matched_rx_token, matched_tx_token)) => (matched_rx_token, matched_tx_token),
        ::core::option::Option::None => return ReceivePollOutcome::None,
      }
    };

    let rx_meta = rx_token.meta();
    rx_token.consume(|frame| {
      match frame {
        [] => {
          return ReceivePollOutcome::PacketProcessed;
        }
        [_, ..] => {}
      }

      match self.inner.caps.medium {
        Medium::Ethernet => {
          if let Some(packet) = self.inner.process_ethernet(sockets, rx_meta, frame)
            && let Err(err) = self.inner.dispatch(tx_token, packet)
          {
            net_debug!("Failed to send response: {:?}", err);
          }
        }
        Medium::Internet => {
          if let Some(packet) = self.inner.process_ip(sockets, rx_meta, frame)
            && let Err(err) =
              self
                .inner
                .dispatch_ip(tx_token, DevicePacketMetadata::default(), packet)
          {
            net_debug!("Failed to send response: {:?}", err);
          }
        }
      }

      ReceivePollOutcome::SocketStateChanged
    })
  }

  fn socket_egress(
    &mut self,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> SocketPollOutcome {
    let _caps = device.capabilities();

    enum EgressError {
      Exhausted,
      Dispatch,
    }

    let mut result = SocketPollOutcome::None;

    for item in sockets.items_mut() {
      match {
        ::core::primitive::bool::then_some(
          !item
            .meta
            .egress_permitted(self.inner.now, |ip_addr| self.inner.has_neighbor(&ip_addr)),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          continue;
        }
        ::core::option::Option::None => {}
      }

      let mut neighbor_addr = None;
      let mut respond =
        |inner: &mut InterfaceInner, meta: DevicePacketMetadata, response: Packet| {
          neighbor_addr = Some(response.ip_repr().dst_addr());
          let t = device.transmit(inner.now).ok_or_else(|| {
            net_debug!("failed to transmit IP: device exhausted");
            EgressError::Exhausted
          })?;

          inner
            .dispatch_ip(t, meta, response)
            .map_err(|_| EgressError::Dispatch)?;

          result = SocketPollOutcome::SocketStateChanged;

          Ok(())
        };

      let result_2 = match &mut item.socket {
        Socket::UserDatagramProtocol(socket) => socket.dispatch(
          &mut self.inner,
          |inner, meta, (internet_protocol, user_datagram_protocol, payload)| {
            respond(
              inner,
              meta,
              Packet::new(
                internet_protocol,
                InternetPayload::UserDatagramProtocol(user_datagram_protocol, payload),
              ),
            )
          },
        ),
        Socket::TransmissionControlProtocol(socket) => socket.dispatch(
          &mut self.inner,
          |inner, meta, (internet_protocol, transmission_control_protocol)| {
            respond(
              inner,
              meta,
              Packet::new(
                internet_protocol,
                InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
              ),
            )
          },
        ),
      };

      match result_2 {
        Err(EgressError::Exhausted) => return SocketPollOutcome::TransmitBufferUnavailable,
        Err(EgressError::Dispatch) => {
          item.meta.neighbor_missing(
            self.inner.now,
            neighbor_addr.expect("non-IP response packet"),
          );
        }
        Ok(()) => {}
      }
    }

    result
  }
}

impl InterfaceInner {
  #[allow(unused)]
  #[must_use]
  pub(crate) fn now(&self) -> Instant {
    self.now
  }

  #[allow(unused)]
  #[must_use]
  pub(crate) fn hardware_address(&self) -> HardwareAddress {
    self.hardware_address
  }

  #[allow(unused)]
  #[must_use]
  pub(crate) fn checksum_caps(&self) -> ChecksumCapabilities {
    self.caps.checksum.clone()
  }

  #[allow(unused)]
  #[must_use]
  pub(crate) fn max_transmission_unit(&self) -> usize {
    self.caps.max_transmission_unit
  }

  #[allow(unused)]
  #[must_use]
  pub(crate) fn internet_packet_size_limit(&self) -> usize {
    self.caps.internet_packet_size_limit()
  }

  #[allow(unused)]
  pub(crate) fn random(&mut self) -> &mut Random {
    &mut self.random
  }

  #[allow(unused)]
  #[must_use]
  pub(crate) fn get_source_address(&self, dst_addr: &InternetAddress) -> Option<InternetAddress> {
    match dst_addr {
      InternetAddress::InternetProtocolVersion4(addr) => self
        .get_version_4_source_address(addr)
        .map(|a| <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(a)),
      InternetAddress::InternetProtocolVersion6(addr) => {
        Some(self.get_version_6_source_address(addr).into())
      }
    }
  }

  #[cfg(test)]
  #[allow(unused)]
  pub(crate) fn set_now(&mut self, now: Instant) {
    self.now = now
  }

  #[cfg(test)]
  #[allow(unused)]
  pub(crate) fn set_ip_addrs(
    &mut self,
    addrs: FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>,
  ) {
    self.internet_addresses = addrs;
  }

  fn check_hardware_addr(addr: &HardwareAddress) {
    match { ::core::primitive::bool::then_some(!addr.is_unicast(), ()) } {
      ::core::option::Option::Some(()) => {
        panic!("Hardware address {addr} is not unicast")
      }
      ::core::option::Option::None => {}
    }
  }

  fn check_ip_addrs(addrs: &[InternetSubnet]) {
    for cidr in addrs {
      match {
        ::core::primitive::bool::then_some(
          !cidr.address().is_unicast() && !cidr.address().is_unspecified(),
          (),
        )
      } {
        ::core::option::Option::Some(()) => {
          panic!("IP address {} is not unicast", cidr.address())
        }
        ::core::option::Option::None => {}
      }
    }
  }

  /// Check whether the interface has the given IP address assigned.
  ///
  /// Always returns true if [`InterfaceInner::any_ip`].
  #[must_use]
  pub(crate) fn has_internet_address<T: Into<InternetAddress>>(&self, addr: T) -> bool {
    match { ::core::primitive::bool::then_some(self.any_ip, ()) } {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let addr_2 =
      <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(addr);
    self
      .internet_addresses
      .iter()
      .any(|probe| probe.address() == addr_2)
  }

  /// Check whether the interface listens to given destination multicast IP address.
  #[must_use]
  fn has_multicast_group<T: Into<InternetAddress>>(&self, addr: T) -> bool {
    let addr_2 =
      <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(addr);

    match addr_2 {
      InternetAddress::InternetProtocolVersion4(key) => key == IPV4_MULTICAST_ALL_SYSTEMS,
      InternetAddress::InternetProtocolVersion6(key) => {
        key == IPV6_LINK_LOCAL_ALL_NODES || self.has_solicited_node(key)
      }
      #[allow(unreachable_patterns)]
      _ => false,
    }
  }

  fn process_ip<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    match InternetVersion::of_packet(ip_payload) {
      Ok(InternetVersion::InternetProtocolVersion4) => {
        let ipv4_packet = check!(InternetProtocolVersion4Packet::new_checked(ip_payload));
        self.process_ipv4(sockets, meta, HardwareAddress::Internet, &ipv4_packet)
      }
      Ok(InternetVersion::InternetProtocolVersion6) => {
        let ipv6_packet = check!(InternetProtocolVersion6Packet::new_checked(ip_payload));
        self.process_ipv6(sockets, meta, HardwareAddress::Internet, &ipv6_packet)
      }

      _ => None,
    }
  }

  /// Checks if an address is broadcast, taking into account internet_protocol_version_4 subnet-local
  /// broadcast addresses.
  #[must_use]
  pub(crate) fn is_broadcast(&self, address: &InternetAddress) -> bool {
    match address {
      InternetAddress::InternetProtocolVersion4(address_2) => self.is_broadcast_v4(*address_2),
      InternetAddress::InternetProtocolVersion6(_) => false,
    }
  }

  fn dispatch<Tx>(&mut self, tx_token: Tx, packet: EthernetPacket) -> Result<(), DispatchError>
  where
    Tx: TransmitToken,
  {
    match packet {
      EthernetPacket::AddressResolutionProtocol(arp_repr) => {
        let dst_hardware_addr = match arp_repr {
          AddressResolutionProtocolRepresentation::EthernetIpv4 {
            target_hardware_addr,
            ..
          } => target_hardware_addr,
        };

        self.dispatch_ethernet(tx_token, arp_repr.buffer_len(), |mut frame| {
          frame.set_dst_addr(dst_hardware_addr);
          frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

          let mut packet_2 = AddressResolutionProtocolPacket::new_unchecked(frame.payload_mut());
          arp_repr.emit(&mut packet_2);
        })
      }
      EthernetPacket::Internet(packet_3) => {
        self.dispatch_ip(tx_token, DevicePacketMetadata::default(), packet_3)
      }
    }
  }

  #[must_use]
  fn in_same_network(&self, addr: &InternetAddress) -> bool {
    self
      .internet_addresses
      .iter()
      .any(|cidr| cidr.contains_addr(addr))
  }

  #[must_use]
  fn route(&self, addr: &InternetAddress, timestamp: Instant) -> Option<InternetAddress> {
    match {
      ::core::primitive::bool::then_some(self.in_same_network(addr) || addr.is_broadcast(), ())
    } {
      ::core::option::Option::Some(()) => {
        return Some(*addr);
      }
      ::core::option::Option::None => {}
    }

    self.routes.lookup(addr, timestamp)
  }

  #[must_use]
  fn has_neighbor(&self, addr: &InternetAddress) -> bool {
    match self.route(addr, self.now) {
      Some(_routed_addr) => match self.caps.medium {
        Medium::Ethernet => self.neighbor_cache.lookup(&_routed_addr, self.now).found(),
        Medium::Internet => true,
      },
      None => false,
    }
  }

  fn lookup_hardware_addr<Tx>(
    &mut self,
    tx_token: Tx,
    dst_addr: &InternetAddress,
  ) -> Result<(HardwareAddress, Tx), DispatchError>
  where
    Tx: TransmitToken,
  {
    match { ::core::primitive::bool::then_some(self.is_broadcast(dst_addr), ()) } {
      ::core::option::Option::Some(()) => {
        let hardware_address = match self.caps.medium {
          Medium::Ethernet => HardwareAddress::Ethernet(EthernetAddress::BROADCAST),
          Medium::Internet => unreachable!(),
        };

        return Ok((hardware_address, tx_token));
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(dst_addr.is_multicast(), ()) } {
      ::core::option::Option::Some(()) => {
        let hardware_address = match *dst_addr {
          InternetAddress::InternetProtocolVersion4(addr) => match self.caps.medium {
            Medium::Ethernet => {
              let b = addr.octets();
              HardwareAddress::Ethernet(EthernetAddress::from_bytes(&[
                0x01,
                0x00,
                0x5e,
                (match b {
                  [_, _explicit_element, ..] => _explicit_element,
                }) & 0x7F,
                match b {
                  [_, _, _explicit_element, ..] => _explicit_element,
                },
                match b {
                  [_, _, _, _explicit_element, ..] => _explicit_element,
                },
              ]))
            }
            Medium::Internet => unreachable!(),
          },
          InternetAddress::InternetProtocolVersion6(addr) => match self.caps.medium {
            Medium::Ethernet => {
              let b = addr.octets();
              HardwareAddress::Ethernet(EthernetAddress::from_bytes(&[
                0x33,
                0x33,
                match b {
                  [_, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => {
                    _explicit_element
                  }
                },
                match b {
                  [_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => {
                    _explicit_element
                  }
                },
                match b {
                  [
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _explicit_element,
                    ..,
                  ] => _explicit_element,
                },
                match b {
                  [
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _,
                    _explicit_element,
                    ..,
                  ] => _explicit_element,
                },
              ]))
            }
            Medium::Internet => unreachable!(),
          },
        };

        return Ok((hardware_address, tx_token));
      }
      ::core::option::Option::None => {}
    }

    let dst_addr = self
      .route(dst_addr, self.now)
      .ok_or(DispatchError::NoRoute)?;

    match self.neighbor_cache.lookup(&dst_addr, self.now) {
      NeighborAnswer::Found(hardware_address) => return Ok((hardware_address, tx_token)),
      NeighborAnswer::RateLimited => return Err(DispatchError::NeighborPending),
      NeighborAnswer::NotFound => (),
    }

    match dst_addr {
      InternetAddress::InternetProtocolVersion4(dst_addr)
        if matches!(self.caps.medium, Medium::Ethernet) =>
      {
        net_debug!(
          "address {} not in neighbor cache, sending ARP request",
          dst_addr
        );
        let src_hardware_addr = self.hardware_address.ethernet_or_panic();

        let arp_repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
          operation: AddressResolutionProtocolOperation::Request,
          source_hardware_addr: src_hardware_addr,
          source_protocol_addr: self
            .get_version_4_source_address(&dst_addr)
            .ok_or(DispatchError::NoRoute)?,
          target_hardware_addr: EthernetAddress::BROADCAST,
          target_protocol_addr: dst_addr,
        };

        if let Err(e) = self.dispatch_ethernet(tx_token, arp_repr.buffer_len(), |mut frame| {
          frame.set_dst_addr(EthernetAddress::BROADCAST);
          frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

          arp_repr.emit(&mut AddressResolutionProtocolPacket::new_unchecked(
            frame.payload_mut(),
          ))
        }) {
          net_debug!("Failed to dispatch ARP request: {:?}", e);
          return Err(DispatchError::NeighborPending);
        }
      }

      InternetAddress::InternetProtocolVersion6(dst_addr) => {
        net_debug!(
          "address {} not in neighbor cache, sending Neighbor Solicitation",
          dst_addr
        );

        let solicit = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
          NeighborDiscoveryRepresentation::NeighborSolicit {
            target_addr: dst_addr,
            lladdr: Some(<crate::wire::RawHardwareAddress as ::core::convert::From<
              crate::wire::HardwareAddress,
            >>::from(self.hardware_address)),
          },
        );

        let packet = Packet::new_ipv6(
          InternetProtocolVersion6Representation {
            src_addr: self.get_version_6_source_address(&dst_addr),
            dst_addr: dst_addr.solicited_node(),
            next_header: InternetProtocol::InternetControlMessageProtocolVersion6,
            payload_len: solicit.buffer_len(),
            hop_limit: 0xff,
          },
          InternetPayload::InternetControlMessageProtocolVersion6(solicit),
        );

        if let Err(e) = self.dispatch_ip(tx_token, DevicePacketMetadata::default(), packet) {
          net_debug!("Failed to dispatch NDISC solicit: {:?}", e);
          return Err(DispatchError::NeighborPending);
        }
      }

      #[allow(unreachable_patterns)]
      _ => (),
    }

    self.neighbor_cache.limit_rate(self.now);
    Err(DispatchError::NeighborPending)
  }

  fn flush_neighbor_cache(&mut self) {
    self.neighbor_cache.flush()
  }

  fn dispatch_ip<Tx: TransmitToken>(
    &mut self,

    #[allow(unused_mut)] mut tx_token: Tx,
    meta: DevicePacketMetadata,
    packet: Packet,
  ) -> Result<(), DispatchError> {
    let mut ip_repr = packet.ip_repr();
    assert!(!ip_repr.dst_addr().is_unspecified());

    let caps = self.caps.clone();

    let mut total_len = ip_repr.buffer_len();

    if matches!(self.caps.medium, Medium::Ethernet) {
      total_len = EthernetFrame::<&[u8]>::buffer_len(total_len);
    }

    let (dst_hardware_addr, mut tx_token_3) = match self.caps.medium {
      Medium::Ethernet => match self.lookup_hardware_addr(tx_token, &ip_repr.dst_addr())? {
        (HardwareAddress::Ethernet(addr), tx_token_2) => (addr, tx_token_2),
        (_, _) => unreachable!(),
      },
      Medium::Internet => (EthernetAddress([0; 6]), tx_token),
    };

    let emit_ethernet = |repr: &InternetRepresentation, tx_buffer: &mut [u8]| {
      let mut frame = EthernetFrame::new_unchecked(tx_buffer);

      let src_addr = self.hardware_address.ethernet_or_panic();
      frame.set_src_addr(src_addr);
      frame.set_dst_addr(dst_hardware_addr);

      match repr.version() {
        InternetVersion::InternetProtocolVersion4 => {
          frame.set_ethertype(EthernetProtocol::InternetProtocolVersion4)
        }
        InternetVersion::InternetProtocolVersion6 => {
          frame.set_ethertype(EthernetProtocol::InternetProtocolVersion6)
        }
      }
    };

    let emit_ip = |repr: &InternetRepresentation, tx_buffer: &mut [u8]| {
      repr.emit(&mut *tx_buffer, &self.caps.checksum);

      let payload = &mut tx_buffer[repr.header_len()..];
      packet.emit_payload(repr, payload, &caps)
    };

    let total_ip_len = ip_repr.buffer_len();

    match &mut ip_repr {
      InternetRepresentation::InternetProtocolVersion4(_) => {
        let should_fragment = total_ip_len > self.caps.internet_packet_size_limit();

        match ::core::primitive::bool::then_some(should_fragment, ()) {
          ::core::option::Option::Some(()) => {
            net_debug!(
              "Dropping an IPv4 packet larger than the device maximum transmission unit."
            );
            Ok(())
          }
          ::core::option::Option::None => {
            tx_token_3.set_meta(meta);

            tx_token_3.consume(total_len, |mut tx_buffer| {
              if matches!(self.caps.medium, Medium::Ethernet) {
                emit_ethernet(&ip_repr, tx_buffer);
                tx_buffer = &mut tx_buffer[EthernetFrame::<&[u8]>::header_len()..];
              }

              emit_ip(&ip_repr, tx_buffer);
            });

            Ok(())
          }
        }
      }

      InternetRepresentation::InternetProtocolVersion6(_) => {
        match {
          ::core::primitive::bool::then_some(
            total_ip_len > self.caps.internet_packet_size_limit(),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            net_debug!("IPv6 fragmentation support is unimplemented. Dropping.");
            Ok(())
          }
          ::core::option::Option::None => {
            tx_token_3.consume(total_len, |mut tx_buffer| {
              if matches!(self.caps.medium, Medium::Ethernet) {
                emit_ethernet(&ip_repr, tx_buffer);
                tx_buffer = &mut tx_buffer[EthernetFrame::<&[u8]>::header_len()..];
              }

              emit_ip(&ip_repr, tx_buffer);
            });
            Ok(())
          }
        }
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispatchError {
  /// No route to dispatch this packet. Retrying won't help unless
  /// configuration is changed.
  NoRoute,
  /// We do have a route to dispatch this packet, but we haven't discovered
  /// the neighbor for it yet. Discovery has been initiated, dispatch
  /// should be retried later.
  NeighborPending,
}
