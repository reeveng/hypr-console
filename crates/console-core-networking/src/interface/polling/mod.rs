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

use super::neighbor;
use super::socket_set::SocketSet;
use crate::capacity::INTERFACE_ADDRESS_CAPACITY;
use crate::device::DevicePacketMetadata;
use crate::device::{Device, DeviceCapabilities, Medium, ReceiveToken, TransmitToken};
use crate::interface::Routes;
use crate::random::Random;
use crate::socket::*;
use crate::time::{Duration, Instant};

use crate::wire::*;

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "Packet decoding shares one early return that logs malformed input and discards the frame across all protocol handlers."
  )
)]
macro_rules! check {
  ($e:expr) => {
    match $e {
      Ok(x) => x,
      Err(_error) => {
        net_trace!("interface: malformed packet");
        return Ok(Default::default());
      }
    }
  };
}
use check;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SocketPollOutcome {
  None,
  SocketStateChanged,
  TransmitBufferUnavailable,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ReceivePollOutcome {
  None,
  PacketProcessed,
  SocketStateChanged,
}

pub struct Interface {
  pub(crate) inner: Context,
}

pub struct Context {
  caps: DeviceCapabilities,
  now: Instant,
  random: Random,

  neighbor_cache: neighbor::Cache,
  hardware_address: HardwareAddress,
  internet_addresses: FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>,
  any_ip: bool,
  routes: Routes,
}

#[non_exhaustive]
pub struct Configuration {
  pub random_seed: u64,

  pub hardware_address: HardwareAddress,
}

impl Configuration {
  pub fn new(
    hardware_address: HardwareAddress,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Configuration {
      random_seed: 0,
      hardware_address,
    })
  }
}

use console_core_effect::portable::Effect;
use console_core_never::Never;

#[derive(Debug, PartialEq, Eq)]
pub struct MediumMismatch;

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidAddress;

impl Interface {
  #[doc = "Uses services `Network`."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn new<D: Device + ?Sized>(
    configuration: Configuration,
    now: Instant,
  ) -> impl Effect<Self, MediumMismatch, D> {
    move |device: &mut D| {
      let caps = device.capabilities();

      match (configuration.hardware_address, caps.medium) {
        (HardwareAddress::Ethernet(_), Medium::Ethernet)
        | (HardwareAddress::Internet, Medium::Internet) => {
          let Ok(interface) = Self::from_capabilities(configuration, caps, now);
          Ok(interface)
        }
        (HardwareAddress::Ethernet(_), Medium::Internet)
        | (HardwareAddress::Internet, Medium::Ethernet) => Err(MediumMismatch),
      }
    }
  }

  pub(crate) fn from_capabilities(
    configuration: Configuration,
    caps: DeviceCapabilities,
    now: Instant,
  ) -> Result<Self, Never> {
    let Ok(random) = Random::new(configuration.random_seed);

    Ok(Interface {
      inner: Context {
        now,
        caps,
        hardware_address: configuration.hardware_address,
        internet_addresses: FixedVec::new(),
        any_ip: false,
        routes: {
          let Ok(explicit_value) = Routes::new();
          explicit_value
        },
        neighbor_cache: {
          let Ok(explicit_value) = neighbor::Cache::new();
          explicit_value
        },
        random,
      },
    })
  }

  pub fn context(&mut self) -> core::result::Result<&mut Context, console_core_never::Never> {
    Ok(&mut self.inner)
  }

  pub fn hardware_address(
    &self,
  ) -> core::result::Result<HardwareAddress, console_core_never::Never> {
    Ok(self.inner.hardware_address)
  }

  pub fn set_hardware_address(&mut self, addr: HardwareAddress) -> Result<(), InvalidAddress> {
    let Ok(kind) = addr.is_unicast();

    match (self.inner.caps.medium, kind) {
      (Medium::Ethernet, crate::explicit_answers::Unicast::Unicast) => {
        self.inner.hardware_address = addr;
        self
          .inner
          .flush_neighbor_cache()
          .map_err(|never| match never {})
      }
      (Medium::Internet, _) | (Medium::Ethernet, crate::explicit_answers::Unicast::Other) => {
        Err(InvalidAddress)
      }
    }
  }

  pub fn internet_addresses(
    &self,
  ) -> core::result::Result<&[InternetSubnet], console_core_never::Never> {
    Ok(self.inner.internet_addresses.as_slice())
  }

  pub fn version_4_address(
    &self,
  ) -> core::result::Result<Option<InternetProtocolVersion4Address>, console_core_never::Never>
  {
    self.inner.version_4_address()
  }

  pub fn version_6_address(
    &self,
  ) -> core::result::Result<Option<InternetProtocolVersion6Address>, console_core_never::Never>
  {
    self.inner.version_6_address()
  }

  pub fn get_source_address(
    &self,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<Option<InternetAddress>, console_core_never::Never> {
    self.inner.get_source_address(dst_addr)
  }

  pub fn get_version_4_source_address(
    &self,
    dst_addr: &InternetProtocolVersion4Address,
  ) -> core::result::Result<Option<InternetProtocolVersion4Address>, console_core_never::Never>
  {
    self.inner.get_version_4_source_address(dst_addr)
  }

  pub fn get_version_6_source_address(
    &self,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    self.inner.get_version_6_source_address(dst_addr)
  }

  pub fn update_internet_addresses<
    F: FnOnce(&mut FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>),
  >(
    &mut self,
    f: F,
  ) -> Result<(), InvalidAddress> {
    let mut proposed = self.inner.internet_addresses.clone();
    f(&mut proposed);

    for subnet in proposed.iter() {
      let Ok(address) = subnet.address();
      let Ok(unicast) = address.is_unicast();
      let Ok(specification) = address.is_unspecified();

      match (unicast, specification) {
        (crate::explicit_answers::Unicast::Unicast, _)
        | (
          crate::explicit_answers::Unicast::Other,
          crate::explicit_answers::Specification::Unspecified,
        ) => {}
        (
          crate::explicit_answers::Unicast::Other,
          crate::explicit_answers::Specification::Specified,
        ) => return Err(InvalidAddress),
      }
    }

    self.inner.internet_addresses = proposed;
    let Ok(()) = self.inner.flush_neighbor_cache();
    Ok(())
  }

  pub fn has_internet_address<T: Into<InternetAddress>>(
    &self,
    addr: T,
  ) -> core::result::Result<crate::explicit_answers::Presence, console_core_never::Never> {
    self.inner.has_internet_address(addr)
  }

  pub fn routes(&self) -> core::result::Result<&Routes, console_core_never::Never> {
    Ok(&self.inner.routes)
  }

  pub fn routes_mut(&mut self) -> core::result::Result<&mut Routes, console_core_never::Never> {
    Ok(&mut self.inner.routes)
  }

  pub fn set_any_ip(
    &mut self,
    any_ip: crate::explicit_answers::AnyInternetAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.inner.any_ip = matches!(any_ip, crate::explicit_answers::AnyInternetAddress::Enabled);
    };

    Ok(())
  }

  pub fn any_ip(
    &self,
  ) -> core::result::Result<crate::explicit_answers::AnyInternetAddress, console_core_never::Never>
  {
    Ok(crate::explicit_answers::AnyInternetAddress::from(
      self.inner.any_ip,
    ))
  }

  const POLL_BUDGET: u32 = 256;

  #[doc = "Process at most 256 frames and 256 transmit rounds so a busy device yields to its caller."]
  #[doc = "Uses services `Network`."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn poll<D: Device + ?Sized>(
    &mut self,
    timestamp: Instant,
    sockets: &mut SocketSet<'_>,
  ) -> impl Effect<SocketPollOutcome, Never, D> {
    move |device: &mut D| {
      let Ok(()) = self.poll_maintenance(timestamp);
      let mut outcome = SocketPollOutcome::None;

      for _frame in 0..Self::POLL_BUDGET {
        let Ok(received) = self.poll_receive(timestamp, sockets).run(device);

        match received {
          ReceivePollOutcome::None => break,
          ReceivePollOutcome::PacketProcessed => {}
          ReceivePollOutcome::SocketStateChanged => {
            outcome = SocketPollOutcome::SocketStateChanged
          }
        }
      }

      for _attempt in 0..Self::POLL_BUDGET {
        let Ok(sent) = self.poll_transmit(timestamp, sockets).run(device);

        match sent {
          SocketPollOutcome::None => break,
          SocketPollOutcome::TransmitBufferUnavailable => return Ok(sent),
          SocketPollOutcome::SocketStateChanged => outcome = sent,
        }
      }

      Ok(outcome)
    }
  }

  #[doc = "Uses services `Network`."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn poll_transmit<D: Device + ?Sized>(
    &mut self,
    timestamp: Instant,
    sockets: &mut SocketSet<'_>,
  ) -> impl Effect<SocketPollOutcome, Never, D> {
    move |device: &mut D| {
      self.inner.now = timestamp;
      self.socket_egress(device, sockets)
    }
  }

  #[doc = "Uses services `Network`."]
  #[must_use = "this effect does nothing until it is run"]
  pub fn poll_receive<D: Device + ?Sized>(
    &mut self,
    timestamp: Instant,
    sockets: &mut SocketSet<'_>,
  ) -> impl Effect<ReceivePollOutcome, Never, D> {
    move |device: &mut D| {
      self.inner.now = timestamp;
      self.socket_ingress(device, sockets)
    }
  }

  pub fn poll_maintenance(
    &mut self,
    timestamp: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.inner.now = timestamp;
    Ok(())
  }

  pub fn poll_at(
    &mut self,
    timestamp: Instant,
    sockets: &SocketSet<'_>,
  ) -> core::result::Result<Option<Instant>, console_core_never::Never> {
    self.inner.now = timestamp;

    let Ok(items) = sockets.items();
    let res = items
      .flat_map(move |item| {
        let Ok(socket_poll_at) = item.socket.poll_at(&mut self.inner);

        let Ok(poll_at) = item.meta.poll_at(
          socket_poll_at,
          |ip_addr| {
            let Ok(has_neighbor) = self.inner.has_neighbor(&ip_addr);

            has_neighbor
          },
          timestamp,
        );

        match poll_at {
          PollAt::Ingress => None,
          PollAt::Time(instant) => Some(instant),
          PollAt::Now => Some({
            let Ok(explicit_value) = Instant::from_millis(0);
            explicit_value
          }),
        }
      })
      .min();

    Ok(res)
  }

  pub fn poll_delay(
    &mut self,
    timestamp: Instant,
    sockets: &SocketSet<'_>,
  ) -> core::result::Result<Option<Duration>, console_core_never::Never> {
    let Ok(own_poll_at) = self.poll_at(timestamp, sockets);

    Ok(match own_poll_at {
      Some(poll_at) => match poll_at.cmp(&timestamp) {
        core::cmp::Ordering::Greater => Some(poll_at - timestamp),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Less => {
          let Ok(duration) = Duration::from_millis(0);

          Some(duration)
        }
      },
      None => None,
    })
  }

  fn socket_ingress(
    &mut self,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> core::result::Result<ReceivePollOutcome, console_core_never::Never> {
    let (rx_token, tx_token) = {
      let optional_rx_token = device.receive(self.inner.now);

      match optional_rx_token {
        Some((matched_rx_token, matched_tx_token)) => (matched_rx_token, matched_tx_token),
        None => return Ok(ReceivePollOutcome::None),
      }
    };

    let Ok(rx_meta) = rx_token.meta();

    Ok(rx_token.consume(move |frame| {
      match frame {
        [] => {
          return ReceivePollOutcome::PacketProcessed;
        }
        [_, ..] => {}
      }

      match self.inner.caps.medium {
        Medium::Ethernet => {
          let Ok(process_ethernet) = self.inner.process_ethernet(sockets, rx_meta, frame);

          match process_ethernet {
            Some(packet) => match self.inner.dispatch(tx_token, packet) {
              Ok(()) => {}
              Err(err) => {
                net_debug!("Failed to send response: {:?}", err);
              }
            },
            None => {}
          }
        }
        Medium::Internet => {
          let Ok(process_ip) = self.inner.process_ip(sockets, rx_meta, frame);

          match process_ip {
            Some(packet) => {
              match self
                .inner
                .dispatch_ip(tx_token, DevicePacketMetadata::default(), packet)
              {
                Ok(()) => {}
                Err(err) => {
                  net_debug!("Failed to send response: {:?}", err);
                }
              }
            }
            None => {}
          }
        }
      }

      ReceivePollOutcome::SocketStateChanged
    }))
  }

  fn socket_egress(
    &mut self,
    device: &mut (impl Device + ?Sized),
    sockets: &mut SocketSet<'_>,
  ) -> core::result::Result<SocketPollOutcome, console_core_never::Never> {
    enum EgressError {
      Exhausted,
      Dispatch(InternetAddress),
    }

    let mut result = SocketPollOutcome::None;

    let Ok(items_mut) = sockets.items_mut();

    for item in items_mut {
      {
        let Ok(egress_permitted) = item.meta.egress_permitted(self.inner.now, |ip_addr| {
          let Ok(has_neighbor) = self.inner.has_neighbor(&ip_addr);

          has_neighbor
        });

        match egress_permitted {
          crate::explicit_answers::Egress::Denied => {
            continue;
          }
          crate::explicit_answers::Egress::Permitted => {}
        }
      }

      let outcome = &mut result;
      let transmitter = &mut *device;
      let mut respond =
        move |inner: &mut Context, meta: DevicePacketMetadata, response: Packet| {
          let Ok(ip_repr) = response.ip_repr();
          let Ok(dst_addr) = ip_repr.dst_addr();

          let t = transmitter.transmit(inner.now).ok_or_else(|| {
            net_debug!("failed to transmit IP: device exhausted");
            EgressError::Exhausted
          })?;

          inner
            .dispatch_ip(t, meta, response)
            .map_err(|_failure| EgressError::Dispatch(dst_addr))?;

          *outcome = SocketPollOutcome::SocketStateChanged;

          Ok(())
        };

      let result_2 = match &mut item.socket {
        Socket::UserDatagramProtocol(socket) => socket.dispatch(
          &mut self.inner,
          move |inner, meta, (internet_protocol, user_datagram_protocol, payload)| {
            let Ok(packet) = Packet::new(
              internet_protocol,
              InternetPayload::UserDatagramProtocol(user_datagram_protocol, payload),
            );

            respond(inner, meta, packet)
          },
        ),
        Socket::TransmissionControlProtocol(socket) => socket.dispatch(
          &mut self.inner,
          move |inner, meta, (internet_protocol, transmission_control_protocol)| {
            let Ok(packet) = Packet::new(
              internet_protocol,
              InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
            );

            respond(inner, meta, packet)
          },
        ),
      };

      match result_2 {
        Err(EgressError::Exhausted) => return Ok(SocketPollOutcome::TransmitBufferUnavailable),
        Err(EgressError::Dispatch(neighbor)) => {
          let Ok(()) = item.meta.neighbor_missing(self.inner.now, neighbor);
        }
        Ok(()) => {}
      }
    }

    Ok(result)
  }
}

impl Context {
  pub(crate) fn now(&self) -> core::result::Result<Instant, console_core_never::Never> {
    Ok(self.now)
  }

  pub(crate) fn internet_packet_size_limit(
    &self,
  ) -> core::result::Result<u32, console_core_never::Never> {
    self.caps.internet_packet_size_limit()
  }

  pub(crate) fn random(
    &mut self,
  ) -> core::result::Result<&mut Random, console_core_never::Never> {
    Ok(&mut self.random)
  }

  pub(crate) fn get_source_address(
    &self,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<Option<InternetAddress>, console_core_never::Never> {
    Ok(match dst_addr {
      InternetAddress::InternetProtocolVersion4(addr) => {
        let Ok(version_4_source_address) = self.get_version_4_source_address(addr);

        version_4_source_address.map(Into::<crate::wire::InternetAddress>::into)
      }
      InternetAddress::InternetProtocolVersion6(addr) => {
        let Ok(version_6_source_address) = self.get_version_6_source_address(addr);

        Some(Into::<crate::wire::InternetAddress>::into(
          version_6_source_address,
        ))
      }
    })
  }

  #[cfg(test)]
  pub(crate) fn set_now(
    &mut self,
    now: Instant,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.now = now;

    Ok(())
  }

  #[cfg(test)]
  pub(crate) fn set_ip_addrs(
    &mut self,
    addrs: FixedVec<InternetSubnet, INTERFACE_ADDRESS_CAPACITY>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.internet_addresses = addrs;
    };

    Ok(())
  }

  pub(crate) fn has_internet_address<T: Into<InternetAddress>>(
    &self,
    addr: T,
  ) -> core::result::Result<crate::explicit_answers::Presence, console_core_never::Never> {
    match crate::explicit_answers::Flag::from(self.any_ip) {
      crate::explicit_answers::Flag::Set => {
        return Ok(crate::explicit_answers::Presence::Present);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let addr_2 = Into::<crate::wire::InternetAddress>::into(addr);

    Ok(crate::explicit_answers::Presence::from(
      self.internet_addresses.iter().any(|probe| {
        let Ok(address) = probe.address();

        address == addr_2
      }),
    ))
  }

  fn has_multicast_group<T: Into<InternetAddress>>(
    &self,
    addr: T,
  ) -> core::result::Result<crate::explicit_answers::Presence, console_core_never::Never> {
    use crate::explicit_answers::Presence;

    match Into::<InternetAddress>::into(addr) {
      InternetAddress::InternetProtocolVersion4(key) => {
        Ok(Presence::from(key == IPV4_MULTICAST_ALL_SYSTEMS))
      }
      InternetAddress::InternetProtocolVersion6(IPV6_LINK_LOCAL_ALL_NODES) => {
        Ok(Presence::Present)
      }
      InternetAddress::InternetProtocolVersion6(key) => self.has_solicited_node(key),
    }
  }

  fn process_ip<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    Ok(match InternetVersion::of_packet(ip_payload) {
      Ok(InternetVersion::InternetProtocolVersion4) => {
        let ipv4_packet = check!(InternetProtocolVersion4Packet::new_checked(ip_payload));
        let Ok(process_ipv4) =
          self.process_ipv4(sockets, meta, HardwareAddress::Internet, &ipv4_packet);

        process_ipv4
      }
      Ok(InternetVersion::InternetProtocolVersion6) => {
        let ipv6_packet = check!(InternetProtocolVersion6Packet::new_checked(ip_payload));
        let Ok(process_ipv6) =
          self.process_ipv6(sockets, meta, HardwareAddress::Internet, &ipv6_packet);

        process_ipv6
      }

      Err(crate::wire::Error) => None,
    })
  }

  pub(crate) fn is_broadcast(
    &self,
    address: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::Broadcast, console_core_never::Never> {
    Ok(crate::explicit_answers::Broadcast::from({
      match address {
        InternetAddress::InternetProtocolVersion4(address_2) => {
          let Ok(is_broadcast_v4) = self.is_broadcast_v4(*address_2);

          matches!(
            is_broadcast_v4,
            crate::explicit_answers::Broadcast::Broadcast
          )
        }
        InternetAddress::InternetProtocolVersion6(_) => false,
      }
    }))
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

        let Ok(buffer_len) = arp_repr.buffer_len();

        self.dispatch_ethernet(tx_token, buffer_len, |mut frame| {
          let Ok(()) = frame.set_dst_addr(dst_hardware_addr);
          let Ok(()) = frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

          let Ok(payload_mut) = frame.payload_mut();
          let Ok(mut packet_2) = AddressResolutionProtocolPacket::new_unchecked(payload_mut);
          let Ok(()) = arp_repr.emit(&mut packet_2);
        })
      }
      EthernetPacket::Internet(packet_3) => {
        self.dispatch_ip(tx_token, DevicePacketMetadata::default(), packet_3)
      }
    }
  }

  fn in_same_network(
    &self,
    addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::Network, console_core_never::Never> {
    Ok(crate::explicit_answers::Network::from(
      self.internet_addresses.iter().any(|cidr| {
        let Ok(contains_addr) = cidr.contains_addr(addr);

        matches!(
          contains_addr,
          crate::explicit_answers::Membership::Contained
        )
      }),
    ))
  }

  fn route(
    &self,
    addr: &InternetAddress,
    timestamp: Instant,
  ) -> core::result::Result<Option<InternetAddress>, console_core_never::Never> {
    {
      let match_value = {
        let Ok(in_same_network) = self.in_same_network(addr);

        match crate::explicit_answers::Flag::from(matches!(
          in_same_network,
          crate::explicit_answers::Network::Same
        )) {
          crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::Set,
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::from(matches!(
            {
              let Ok(explicit_value) = addr.is_broadcast();
              explicit_value
            },
            crate::explicit_answers::Broadcast::Broadcast
          )),
        }
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Ok(Some(*addr));
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(lookup) = self.routes.lookup(addr, timestamp);

    Ok(lookup)
  }

  fn has_neighbor(
    &self,
    addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::Presence, console_core_never::Never> {
    Ok(crate::explicit_answers::Presence::from({
      let Ok(route) = self.route(addr, self.now);

      match route {
        Some(_routed_addr) => match self.caps.medium {
          Medium::Ethernet => {
            let Ok(lookup) = self.neighbor_cache.lookup(&_routed_addr, self.now);

            let Ok(found) = lookup.found();

            matches!(found, crate::explicit_answers::NeighborPresence::Found)
          }
          Medium::Internet => true,
        },
        None => false,
      }
    }))
  }

  fn multicast_address(address: InternetAddress) -> Result<EthernetAddress, Never> {
    Ok(match address {
      InternetAddress::InternetProtocolVersion4(ip) => {
        let [_, b, c, d] = ip.octets();
        EthernetAddress([0x01, 0x00, 0x5e, b & 0x7f, c, d])
      }
      InternetAddress::InternetProtocolVersion6(ip) => {
        let [.., a, b, c, d] = ip.octets();
        EthernetAddress([0x33, 0x33, a, b, c, d])
      }
    })
  }

  fn lookup_hardware_addr<Tx: TransmitToken>(
    &mut self,
    tx_token: Tx,
    destination: &InternetAddress,
  ) -> Result<(EthernetAddress, Tx), DispatchError> {
    let source = match self.hardware_address {
      HardwareAddress::Ethernet(addr) => addr,
      HardwareAddress::Internet => return Err(DispatchError::NoRoute),
    };
    let Ok(broadcast) = self.is_broadcast(destination);

    match broadcast {
      crate::explicit_answers::Broadcast::Broadcast => {
        return Ok((EthernetAddress::BROADCAST, tx_token));
      }
      crate::explicit_answers::Broadcast::Other => {}
    }

    let Ok(multicast) = destination.is_multicast();

    match multicast {
      crate::explicit_answers::Multicast::Multicast => {
        let Ok(group) = Self::multicast_address(*destination);
        return Ok((group, tx_token));
      }
      crate::explicit_answers::Multicast::Other => {}
    }

    let Ok(route) = self.route(destination, self.now);
    let next_hop = route.ok_or(DispatchError::NoRoute)?;

    let Ok(lookup) = self.neighbor_cache.lookup(&next_hop, self.now);

    match lookup {
      neighbor::Answer::Found(HardwareAddress::Ethernet(addr)) => return Ok((addr, tx_token)),
      neighbor::Answer::Found(HardwareAddress::Internet) => return Err(DispatchError::NoRoute),
      neighbor::Answer::RateLimited => return Err(DispatchError::NeighborPending),
      neighbor::Answer::NotFound => (),
    }

    match next_hop {
      InternetAddress::InternetProtocolVersion4(dst_addr) => {
        net_debug!(
          "address {} not in neighbor cache, sending ARP request",
          dst_addr
        );

        let Ok(version_4_source_address) = self.get_version_4_source_address(&dst_addr);
        let arp_repr = AddressResolutionProtocolRepresentation::EthernetIpv4 {
          operation: AddressResolutionProtocolOperation::Request,
          source_hardware_addr: source,
          source_protocol_addr: { version_4_source_address.ok_or(DispatchError::NoRoute)? },
          target_hardware_addr: EthernetAddress::BROADCAST,
          target_protocol_addr: dst_addr,
        };

        let Ok(buffer_len) = arp_repr.buffer_len();

        self.dispatch_ethernet(tx_token, buffer_len, |mut frame| {
          let Ok(()) = frame.set_dst_addr(EthernetAddress::BROADCAST);
          let Ok(()) = frame.set_ethertype(EthernetProtocol::AddressResolutionProtocol);

          let Ok(payload_mut) = frame.payload_mut();
          let Ok(mut address_resolution_protocol_packet) =
            AddressResolutionProtocolPacket::new_unchecked(payload_mut);
          let Ok(emit) = arp_repr.emit(&mut address_resolution_protocol_packet);

          emit
        })?;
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

        let Ok(src_addr) = self.get_version_6_source_address(&dst_addr);
        let Ok(packet) = Packet::new_ipv6(
          InternetProtocolVersion6Representation {
            src_addr,
            dst_addr: dst_addr.solicited_node(),
            next_header: InternetProtocol::InternetControlMessageProtocolVersion6,

            payload_len: {
              let Ok(explicit_value) = solicit.buffer_len();
              explicit_value
            },

            hop_limit: 0xff,
          },
          InternetPayload::InternetControlMessageProtocolVersion6(solicit),
        );

        let Ok(group) = Self::multicast_address(InternetAddress::InternetProtocolVersion6(
          dst_addr.solicited_node(),
        ));
        self.emit_ip(
          tx_token,
          DevicePacketMetadata::default(),
          packet,
          Some((source, group)),
        )?;
      }
    }

    let Ok(()) = self.neighbor_cache.limit_rate(self.now);
    Err(DispatchError::NeighborPending)
  }

  fn flush_neighbor_cache(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(flush) = self.neighbor_cache.flush();

      flush
    };

    Ok(())
  }

  fn dispatch_ip<Tx: TransmitToken>(
    &mut self,
    token: Tx,
    meta: DevicePacketMetadata,
    packet: Packet,
  ) -> Result<(), DispatchError> {
    let Ok(repr) = packet.ip_repr();
    let Ok(destination) = repr.dst_addr();
    let Ok(specification) = destination.is_unspecified();

    match specification {
      crate::explicit_answers::Specification::Unspecified => return Err(DispatchError::NoRoute),
      crate::explicit_answers::Specification::Specified => {}
    }

    match self.hardware_address {
      HardwareAddress::Internet => self.emit_ip(token, meta, packet, None),
      HardwareAddress::Ethernet(source) => {
        let (target, ready) = self.lookup_hardware_addr(token, &destination)?;
        self.emit_ip(ready, meta, packet, Some((source, target)))
      }
    }
  }

  fn emit_ip<Tx: TransmitToken>(
    &self,
    mut token: Tx,
    meta: DevicePacketMetadata,
    packet: Packet,
    ethernet: Option<(EthernetAddress, EthernetAddress)>,
  ) -> Result<(), DispatchError> {
    let Ok(repr) = packet.ip_repr();
    let Ok(length) = repr.buffer_len();
    let Ok(limit) = self.caps.internet_packet_size_limit();

    match length.cmp(&limit) {
      core::cmp::Ordering::Greater => {
        net_debug!(
          "Dropping packet of {} bytes above device limit {}",
          length,
          limit
        );
        return Ok(());
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Less => {}
    }

    let Ok(frame_length) = Self::emit_frame_length(ethernet, length);
    let Ok(()) = token.set_meta(meta);
    token.consume(frame_length, move |buffer| {
      let bytes = match ethernet {
        Some((source, target)) => {
          let Ok(mut frame) = EthernetFrame::new_unchecked(&mut *buffer);
          let Ok(()) = frame.set_src_addr(source);
          let Ok(()) = frame.set_dst_addr(target);
          let Ok(version) = repr.version();
          let protocol = match version {
            InternetVersion::InternetProtocolVersion4 => {
              EthernetProtocol::InternetProtocolVersion4
            }
            InternetVersion::InternetProtocolVersion6 => {
              EthernetProtocol::InternetProtocolVersion6
            }
          };
          let Ok(()) = frame.set_ethertype(protocol);
          let Ok(offset) = EthernetFrame::<&[u8]>::header_len();
          let Ok(ip) = crate::slice_storage::region_mut(buffer, offset..);
          ip
        }
        None => buffer,
      };
      let Ok(()) = repr.emit(&mut *bytes, &self.caps.checksum);
      let Ok(header) = repr.header_len();
      let Ok(payload) = crate::slice_storage::region_mut(bytes, header..);
      let Ok(()) = packet.emit_payload(&repr, payload, &self.caps);
    });
    Ok(())
  }

  fn emit_frame_length(
    ethernet: Option<(EthernetAddress, EthernetAddress)>,
    length: u32,
  ) -> core::result::Result<u32, Never> {
    Ok(match ethernet {
      Some((_source, _target)) => {
        let Ok(size) = EthernetFrame::<&[u8]>::buffer_len(length);
        size
      }
      None => length,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispatchError {
  NoRoute,
  NeighborPending,
}

#[cfg(test)]
mod random_seed_tests {
  use super::*;

  #[test]
  fn equal_seeds_start_with_the_same_sequence() {
    let Ok((mut first, _, _)) = crate::tests::setup(Medium::Internet);
    let Ok((mut second, _, _)) = crate::tests::setup(Medium::Ethernet);
    let Ok(one) = first.inner.random();
    let Ok(two) = second.inner.random();
    assert_eq!(one.rand_u32(), two.rand_u32());
  }
}
