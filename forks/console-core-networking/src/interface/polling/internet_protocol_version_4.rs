use super::*;

impl Interface {}

impl InterfaceInner {
  /// Get an IPv4 source address based on a destination address.
  ///
  /// This function tries to find the first IPv4 address from the interface
  /// that is in the same subnet as the destination address. If no such
  /// address is found, the first IPv4 address from the interface is returned.
  #[allow(unused)]
  #[must_use]
  pub(crate) fn get_version_4_source_address(
    &self,
    dst_addr: &InternetProtocolVersion4Address,
  ) -> Option<InternetProtocolVersion4Address> {
    let mut first_ipv4 = None;

    for cidr in self.internet_addresses.iter() {
      #[allow(irrefutable_let_patterns)]
      if let InternetSubnet::InternetProtocolVersion4(cidr_2) = cidr {
        match { ::core::primitive::bool::then_some(cidr_2.contains_addr(dst_addr), ()) } {
          ::core::option::Option::Some(()) => {
            return Some(cidr_2.address());
          }
          ::core::option::Option::None => {}
        }

        match first_ipv4 {
          ::core::option::Option::None => {
            first_ipv4 = Some(cidr_2.address());
          }
          ::core::option::Option::Some(_) => {}
        }
      }
    }

    first_ipv4
  }

  /// Checks if an address is broadcast, taking into account internet_protocol_version_4 subnet-local
  /// broadcast addresses.
  #[must_use]
  pub(crate) fn is_broadcast_v4(&self, address: InternetProtocolVersion4Address) -> bool {
    match { ::core::primitive::bool::then_some(address.is_broadcast(), ()) } {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    self
      .internet_addresses
      .iter()
      .filter_map(|own_cidr| match own_cidr {
        InternetSubnet::InternetProtocolVersion4(own_ip) => own_ip.broadcast(),
        InternetSubnet::InternetProtocolVersion6(_) => None,
      })
      .any(|broadcast_address| address == broadcast_address)
  }

  /// Checks if an internet_protocol_version_4 address is unicast, taking into account subnet broadcast addresses
  #[must_use]
  fn is_unicast_v4(&self, address: InternetProtocolVersion4Address) -> bool {
    address.x_is_unicast() && !self.is_broadcast_v4(address)
  }

  /// Get the first IPv4 address of the interface.
  #[must_use]
  pub fn version_4_address(&self) -> Option<InternetProtocolVersion4Address> {
    self.internet_addresses.iter().find_map(|addr| match *addr {
      InternetSubnet::InternetProtocolVersion4(cidr) => Some(cidr.address()),
      #[allow(unreachable_patterns)]
      _ => None,
    })
  }

  pub(super) fn process_ipv4<'a>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    source_hardware_addr: HardwareAddress,
    ipv4_packet: &InternetProtocolVersion4Packet<&'a [u8]>,
  ) -> Option<Packet<'a>> {
    let ipv4_repr = check!(InternetProtocolVersion4Representation::parse(
      ipv4_packet,
      &self.caps.checksum
    ));

    match {
      ::core::primitive::bool::then_some(
        !self.is_unicast_v4(ipv4_repr.src_addr) && !ipv4_repr.src_addr.is_unspecified(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        net_debug!("non-unicast or unspecified source address");
        return None;
      }
      ::core::option::Option::None => {}
    }

    let ip_payload = ipv4_packet.payload();

    let ip_repr = InternetRepresentation::InternetProtocolVersion4(ipv4_repr);

    let handled_by_raw_socket = false;

    match {
      ::core::primitive::bool::then_some(
        !self.has_internet_address(ipv4_repr.dst_addr)
          && !self.has_multicast_group(ipv4_repr.dst_addr)
          && !self.is_broadcast_v4(ipv4_repr.dst_addr),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        match { ::core::primitive::bool::then_some(!ipv4_repr.dst_addr.x_is_unicast(), ()) } {
          ::core::option::Option::Some(()) => {
            net_trace!(
              "Rejecting IPv4 packet; {} is not a unicast address",
              ipv4_repr.dst_addr
            );
            return None;
          }
          ::core::option::Option::None => {}
        }

        match {
          ::core::primitive::bool::then_some(
            self
              .routes
              .lookup(
                &InternetAddress::InternetProtocolVersion4(ipv4_repr.dst_addr),
                self.now,
              )
              .is_none_or(|router_addr| !self.has_internet_address(router_addr)),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            net_trace!("Rejecting IPv4 packet; no matching routes");

            return None;
          }
          ::core::option::Option::None => {}
        }

        net_trace!("Rejecting IPv4 packet; no assigned address");
        return None;
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.is_unicast_v4(ipv4_repr.dst_addr), ()) } {
      ::core::option::Option::Some(()) => {
        self.neighbor_cache.reset_expiry_if_existing(
          InternetAddress::InternetProtocolVersion4(ipv4_repr.src_addr),
          source_hardware_addr,
          self.now,
        );
      }
      ::core::option::Option::None => {}
    }

    match ipv4_repr.next_header {
      InternetProtocol::InternetControlMessageProtocol => {
        self.process_icmpv4(sockets, ipv4_repr, ip_payload)
      }

      InternetProtocol::UserDatagramProtocol => {
        self.process_udp(sockets, meta, handled_by_raw_socket, ip_repr, ip_payload)
      }

      InternetProtocol::TransmissionControlProtocol => {
        self.process_tcp(sockets, handled_by_raw_socket, ip_repr, ip_payload)
      }

      _ if handled_by_raw_socket => None,

      _ => {
        let payload_len =
          icmp_reply_payload_len(ip_payload.len(), IPV4_MIN_MTU, ipv4_repr.buffer_len());
        let icmp_reply_repr =
          InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::ProtoUnreachable,
            header: ipv4_repr,
            data: &ip_payload[0..payload_len],
          };
        self.icmpv4_reply(ipv4_repr, icmp_reply_repr)
      }
    }
  }

  pub(super) fn process_arp<'frame>(
    &mut self,
    timestamp: Instant,
    eth_frame: &EthernetFrame<&'frame [u8]>,
  ) -> Option<EthernetPacket<'frame>> {
    let arp_packet = check!(AddressResolutionProtocolPacket::new_checked(
      eth_frame.payload()
    ));
    let arp_repr = check!(AddressResolutionProtocolRepresentation::parse(&arp_packet));

    match arp_repr {
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation,
        source_hardware_addr,
        source_protocol_addr,
        target_protocol_addr,
        ..
      } => {
        match {
          ::core::primitive::bool::then_some(!self.has_internet_address(target_protocol_addr), ())
        } {
          ::core::option::Option::Some(()) => {
            return None;
          }
          ::core::option::Option::None => {}
        }

        if let AddressResolutionProtocolOperation::Unknown(_) = operation {
          net_debug!("address_resolution_protocol: unknown operation code");
          return None;
        }

        match {
          ::core::primitive::bool::then_some(
            !source_protocol_addr.x_is_unicast() || !source_hardware_addr.is_unicast(),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            net_debug!("address_resolution_protocol: non-unicast source address");
            return None;
          }
          ::core::option::Option::None => {}
        }

        match {
          ::core::primitive::bool::then_some(
            !self.in_same_network(&InternetAddress::InternetProtocolVersion4(
              source_protocol_addr,
            )),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            net_debug!(
              "address_resolution_protocol: source IP address not in same network as us"
            );
            return None;
          }
          ::core::option::Option::None => {}
        }

        self.neighbor_cache.fill(
          <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(
            source_protocol_addr,
          ),
          <_ as ::core::convert::Into<crate::wire::HardwareAddress>>::into(source_hardware_addr),
          timestamp,
        );

        match {
          ::core::primitive::bool::then_some(
            operation == AddressResolutionProtocolOperation::Request,
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            let src_hardware_addr = self.hardware_address.ethernet_or_panic();

            Some(EthernetPacket::AddressResolutionProtocol(
              AddressResolutionProtocolRepresentation::EthernetIpv4 {
                operation: AddressResolutionProtocolOperation::Reply,
                source_hardware_addr: src_hardware_addr,
                source_protocol_addr: target_protocol_addr,
                target_hardware_addr: source_hardware_addr,
                target_protocol_addr: source_protocol_addr,
              },
            ))
          }
          ::core::option::Option::None => None,
        }
      }
    }
  }

  pub(super) fn process_icmpv4<'frame>(
    &mut self,
    _sockets: &mut SocketSet,
    ip_repr: InternetProtocolVersion4Representation,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    let icmp_packet = check!(InternetControlMessageProtocolVersion4Packet::new_checked(
      ip_payload
    ));
    let icmp_repr = check!(InternetControlMessageProtocolVersion4Representation::parse(
      &icmp_packet,
      &self.caps.checksum
    ));

    match icmp_repr {
      InternetControlMessageProtocolVersion4Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => {
        let icmp_reply_repr = InternetControlMessageProtocolVersion4Representation::EchoReply {
          ident,
          seq_no,
          data,
        };
        self.icmpv4_reply(ip_repr, icmp_reply_repr)
      }

      InternetControlMessageProtocolVersion4Representation::EchoReply { .. } => None,

      InternetControlMessageProtocolVersion4Representation::DstUnreachable { .. }
      | InternetControlMessageProtocolVersion4Representation::TimeExceeded { .. } => None,
    }
  }

  #[must_use]
  pub(super) fn icmpv4_reply<'frame, 'internet_control_message_protocol: 'frame>(
    &self,
    ipv4_repr: InternetProtocolVersion4Representation,
    icmp_repr: InternetControlMessageProtocolVersion4Representation<
      'internet_control_message_protocol,
    >,
  ) -> Option<Packet<'frame>> {
    match { ::core::primitive::bool::then_some(!self.is_unicast_v4(ipv4_repr.src_addr), ()) } {
      ::core::option::Option::Some(()) => None,
      ::core::option::Option::None => {
        match { ::core::primitive::bool::then_some(self.is_unicast_v4(ipv4_repr.dst_addr), ()) } {
          ::core::option::Option::Some(()) => {
            let ipv4_reply_repr = InternetProtocolVersion4Representation {
              src_addr: ipv4_repr.dst_addr,
              dst_addr: ipv4_repr.src_addr,
              next_header: InternetProtocol::InternetControlMessageProtocol,
              payload_len: icmp_repr.buffer_len(),
              hop_limit: 64,
            };
            Some(Packet::new_ipv4(
              ipv4_reply_repr,
              InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
            ))
          }
          ::core::option::Option::None => match {
            ::core::primitive::bool::then_some(self.is_broadcast_v4(ipv4_repr.dst_addr), ())
          } {
            ::core::option::Option::Some(()) => match icmp_repr {
              InternetControlMessageProtocolVersion4Representation::EchoReply { .. } => {
                match self.version_4_address() {
                  Some(src_addr) => {
                    let ipv4_reply_repr = InternetProtocolVersion4Representation {
                      src_addr,
                      dst_addr: ipv4_repr.src_addr,
                      next_header: InternetProtocol::InternetControlMessageProtocol,
                      payload_len: icmp_repr.buffer_len(),
                      hop_limit: 64,
                    };
                    Some(Packet::new_ipv4(
                      ipv4_reply_repr,
                      InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
                    ))
                  }
                  None => None,
                }
              }
              InternetControlMessageProtocolVersion4Representation::EchoRequest { .. }
              | InternetControlMessageProtocolVersion4Representation::DstUnreachable { .. }
              | InternetControlMessageProtocolVersion4Representation::TimeExceeded { .. } => None,
            },
            ::core::option::Option::None => None,
          },
        }
      }
    }
  }
}
