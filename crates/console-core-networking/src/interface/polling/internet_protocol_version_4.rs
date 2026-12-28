use super::*;

impl Interface {}

impl Context {
  pub(crate) fn get_version_4_source_address(
    &self,
    dst_addr: &InternetProtocolVersion4Address,
  ) -> core::result::Result<Option<InternetProtocolVersion4Address>, console_core_never::Never>
  {
    let mut first_ipv4 = None;

    for cidr in self.internet_addresses.iter() {
      match cidr {
        InternetSubnet::InternetProtocolVersion4(cidr_2) => {
          let Ok(contains_addr) = cidr_2.contains_addr(dst_addr);

          match contains_addr {
            crate::explicit_answers::Membership::Contained => {
              let Ok(address) = cidr_2.address();
              return Ok(Some(address));
            }
            crate::explicit_answers::Membership::Outside => {}
          }

          let Ok(address) = cidr_2.address();
          first_ipv4.get_or_insert(address);
        }
        InternetSubnet::InternetProtocolVersion6(_) => {}
      }
    }

    Ok(first_ipv4)
  }

  pub(crate) fn is_broadcast_v4(
    &self,
    address: InternetProtocolVersion4Address,
  ) -> core::result::Result<crate::explicit_answers::Broadcast, console_core_never::Never> {
    match crate::explicit_answers::Flag::from(address.is_broadcast()) {
      crate::explicit_answers::Flag::Set => {
        return Ok(crate::explicit_answers::Broadcast::Broadcast);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(crate::explicit_answers::Broadcast::from(
      self
        .internet_addresses
        .iter()
        .flat_map(|own_cidr| match own_cidr {
          InternetSubnet::InternetProtocolVersion4(own_ip) => {
            let Ok(broadcast) = own_ip.broadcast();

            broadcast
          }
          InternetSubnet::InternetProtocolVersion6(_) => None,
        })
        .any(|broadcast_address| address == broadcast_address),
    ))
  }

  fn is_unicast_v4(
    &self,
    address: InternetProtocolVersion4Address,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    use crate::explicit_answers::{Broadcast, Unicast};

    let Ok(unicast) = address.x_is_unicast();

    match unicast {
      Unicast::Other => Ok(Unicast::Other),
      Unicast::Unicast => {
        let Ok(broadcast) = self.is_broadcast_v4(address);

        Ok(match broadcast {
          Broadcast::Broadcast => Unicast::Other,
          Broadcast::Other => Unicast::Unicast,
        })
      }
    }
  }

  pub fn version_4_address(
    &self,
  ) -> core::result::Result<Option<InternetProtocolVersion4Address>, console_core_never::Never>
  {
    Ok(self.internet_addresses.iter().find_map(|addr| match *addr {
      InternetSubnet::InternetProtocolVersion4(cidr) => {
        let Ok(address) = cidr.address();

        Some(address)
      }
      InternetSubnet::InternetProtocolVersion6(_) => None,
    }))
  }

  pub(super) fn process_ipv4<'a>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    source_hardware_addr: HardwareAddress,
    ipv4_packet: &InternetProtocolVersion4Packet<&'a [u8]>,
  ) -> core::result::Result<Option<Packet<'a>>, console_core_never::Never> {
    let ipv4_repr = check!(InternetProtocolVersion4Representation::parse(
      ipv4_packet,
      &self.caps.checksum
    ));

    {
      let match_value = {
        let Ok(is_unicast_v4) = self.is_unicast_v4(ipv4_repr.src_addr);

        match crate::explicit_answers::Flag::from(!matches!(
          is_unicast_v4,
          crate::explicit_answers::Unicast::Unicast
        )) {
          crate::explicit_answers::Flag::Set => {
            crate::explicit_answers::Flag::from(!ipv4_repr.src_addr.is_unspecified())
          }
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
        }
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          net_debug!("non-unicast or unspecified source address");
          return Ok(None);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(ip_payload) = ipv4_packet.payload();

    let ip_repr = InternetRepresentation::InternetProtocolVersion4(ipv4_repr);

    let handled_by_raw_socket = crate::explicit_answers::RawSocket::Unhandled;

    {
      let match_value = {
        let Ok(has_internet_address) = self.has_internet_address(ipv4_repr.dst_addr);

        match crate::explicit_answers::Flag::from(!matches!(
          has_internet_address,
          crate::explicit_answers::Presence::Present
        )) {
          crate::explicit_answers::Flag::Set => match crate::explicit_answers::Flag::from(
            !matches!(
              {
                let Ok(explicit_value) = self.has_multicast_group(ipv4_repr.dst_addr);
                explicit_value
              },
              crate::explicit_answers::Presence::Present
            ),
          ) {
            crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::from(!matches!(
              {
                let Ok(explicit_value) = self.is_broadcast_v4(ipv4_repr.dst_addr);
                explicit_value
              },
              crate::explicit_answers::Broadcast::Broadcast
            )),
            crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
          },
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
        }
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          let Ok(unicast) = ipv4_repr.dst_addr.x_is_unicast();

          match unicast {
            crate::explicit_answers::Unicast::Other => {
              net_trace!(
                "Rejecting IPv4 packet; {} is not a unicast address",
                ipv4_repr.dst_addr
              );
              return Ok(None);
            }
            crate::explicit_answers::Unicast::Unicast => {}
          }

          let match_value_2 = {
            let Ok(lookup) = self.routes.lookup(
              &InternetAddress::InternetProtocolVersion4(ipv4_repr.dst_addr),
              self.now,
            );

            crate::explicit_answers::Flag::from(lookup.is_none_or(|router_addr| {
              let Ok(has_internet_address) = self.has_internet_address(router_addr);

              !matches!(
                has_internet_address,
                crate::explicit_answers::Presence::Present
              )
            }))
          };

          match match_value_2 {
            crate::explicit_answers::Flag::Set => {
              net_trace!("Rejecting IPv4 packet; no matching routes");

              return Ok(None);
            }
            crate::explicit_answers::Flag::Clear => {}
          }

          net_trace!("Rejecting IPv4 packet; no assigned address");
          return Ok(None);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let Ok(is_unicast_v4) = self.is_unicast_v4(ipv4_repr.dst_addr);

      match is_unicast_v4 {
        crate::explicit_answers::Unicast::Unicast => {
          let Ok(()) = self.neighbor_cache.reset_expiry_if_existing(
            InternetAddress::InternetProtocolVersion4(ipv4_repr.src_addr),
            source_hardware_addr,
            self.now,
          );
        }
        crate::explicit_answers::Unicast::Other => {}
      }
    }

    Ok(match ipv4_repr.next_header {
      InternetProtocol::InternetControlMessageProtocol => {
        let Ok(process_icmpv4) = self.process_icmpv4(sockets, ipv4_repr, ip_payload);

        process_icmpv4
      }

      InternetProtocol::UserDatagramProtocol => {
        let Ok(process_udp) =
          self.process_udp(sockets, meta, handled_by_raw_socket, ip_repr, ip_payload);

        process_udp
      }

      InternetProtocol::TransmissionControlProtocol => {
        let Ok(process_tcp) =
          self.process_tcp(sockets, handled_by_raw_socket, ip_repr, ip_payload);

        process_tcp
      }

      InternetProtocol::HopByHop
      | InternetProtocol::InternetGroupManagementProtocol
      | InternetProtocol::InternetProtocolVersion6Route
      | InternetProtocol::InternetProtocolVersion6Frag
      | InternetProtocol::InternetSecEsp
      | InternetProtocol::InternetSecAh
      | InternetProtocol::InternetControlMessageProtocolVersion6
      | InternetProtocol::InternetProtocolVersion6NoNxt
      | InternetProtocol::InternetProtocolVersion6Opts
      | InternetProtocol::Unknown(_) => {
        match handled_by_raw_socket {
          crate::explicit_answers::RawSocket::Handled => return Ok(None),
          crate::explicit_answers::RawSocket::Unhandled => {}
        }

        let Ok(payload_len) =
          icmp_reply_payload_len(ip_payload, InternetVersion::InternetProtocolVersion4);
        let icmp_reply_repr =
          InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::ProtoUnreachable,
            header: ipv4_repr,
            data: {
              let Ok(part) = crate::slice_storage::region(ip_payload, 0..payload_len);
              part
            },
          };
        let Ok(icmpv4_reply) = self.icmpv4_reply(ipv4_repr, icmp_reply_repr);

        icmpv4_reply
      }
    })
  }

  pub(super) fn process_arp<'frame>(
    &mut self,
    timestamp: Instant,
    eth_frame: &EthernetFrame<&'frame [u8]>,
  ) -> core::result::Result<Option<EthernetPacket<'frame>>, console_core_never::Never> {
    let arp_packet = check!(AddressResolutionProtocolPacket::new_checked({
      let Ok(explicit_value) = eth_frame.payload();
      explicit_value
    }));
    let arp_repr = check!(AddressResolutionProtocolRepresentation::parse(&arp_packet));

    Ok(match arp_repr {
      AddressResolutionProtocolRepresentation::EthernetIpv4 {
        operation,
        source_hardware_addr,
        source_protocol_addr,
        target_protocol_addr,
        ..
      } => {
        {
          let Ok(has_internet_address) = self.has_internet_address(target_protocol_addr);

          match has_internet_address {
            crate::explicit_answers::Presence::Absent => {
              return Ok(None);
            }
            crate::explicit_answers::Presence::Present => {}
          }
        }

        match operation {
          AddressResolutionProtocolOperation::Unknown(_) => {
            net_debug!("address_resolution_protocol: unknown operation code");
            return Ok(None);
          }
          AddressResolutionProtocolOperation::Request
          | AddressResolutionProtocolOperation::Reply => {}
        }

        let flag = match crate::explicit_answers::Flag::from({
          let Ok(unicast) = source_protocol_addr.x_is_unicast();
          !matches!(unicast, crate::explicit_answers::Unicast::Unicast)
        }) {
          crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::Set,
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::from(!matches!(
            {
              let Ok(explicit_value) = source_hardware_addr.is_unicast();
              explicit_value
            },
            crate::explicit_answers::Unicast::Unicast
          )),
        };

        match flag {
          crate::explicit_answers::Flag::Set => {
            net_debug!("address_resolution_protocol: non-unicast source address");
            return Ok(None);
          }
          crate::explicit_answers::Flag::Clear => {}
        }

        {
          let Ok(in_same_network) = self.in_same_network(
            &InternetAddress::InternetProtocolVersion4(source_protocol_addr),
          );

          match in_same_network {
            crate::explicit_answers::Network::Different => {
              net_debug!(
                "address_resolution_protocol: source IP address not in same network as us"
              );
              return Ok(None);
            }
            crate::explicit_answers::Network::Same => {}
          }
        }

        let Ok(()) = self.neighbor_cache.fill(
          Into::<crate::wire::InternetAddress>::into(source_protocol_addr),
          Into::<crate::wire::HardwareAddress>::into(source_hardware_addr),
          timestamp,
        );

        match crate::explicit_answers::Flag::from(
          operation == AddressResolutionProtocolOperation::Request,
        ) {
          crate::explicit_answers::Flag::Set => {
            let src_hardware_addr = match self.hardware_address {
              HardwareAddress::Ethernet(addr) => addr,
              HardwareAddress::Internet => return Ok(None),
            };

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
          crate::explicit_answers::Flag::Clear => None,
        }
      }
    })
  }

  pub(super) fn process_icmpv4<'frame>(
    &mut self,
    _sockets: &mut SocketSet,
    ip_repr: InternetProtocolVersion4Representation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let icmp_packet = check!(InternetControlMessageProtocolVersion4Packet::new_checked(
      ip_payload
    ));
    let icmp_repr = check!(InternetControlMessageProtocolVersion4Representation::parse(
      &icmp_packet,
      &self.caps.checksum
    ));

    Ok(match icmp_repr {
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
        let Ok(icmpv4_reply) = self.icmpv4_reply(ip_repr, icmp_reply_repr);

        icmpv4_reply
      }

      InternetControlMessageProtocolVersion4Representation::EchoReply { .. } => None,

      InternetControlMessageProtocolVersion4Representation::DstUnreachable { .. }
      | InternetControlMessageProtocolVersion4Representation::TimeExceeded { .. } => None,
    })
  }

  pub(super) fn icmpv4_reply<'frame, 'internet_control_message_protocol: 'frame>(
    &self,
    ipv4_repr: InternetProtocolVersion4Representation,
    icmp_repr: InternetControlMessageProtocolVersion4Representation<
      'internet_control_message_protocol,
    >,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let Ok(is_unicast_v4) = self.is_unicast_v4(ipv4_repr.src_addr);

    use crate::explicit_answers::{Broadcast, Unicast};
    let Ok(destination) = self.is_unicast_v4(ipv4_repr.dst_addr);
    let Ok(broadcast) = self.is_broadcast_v4(ipv4_repr.dst_addr);
    let src_addr = match (is_unicast_v4, destination, broadcast, &icmp_repr) {
      (Unicast::Other, _, _, _) => return Ok(None),
      (Unicast::Unicast, Unicast::Unicast, _, _) => ipv4_repr.dst_addr,
      (
        Unicast::Unicast,
        Unicast::Other,
        Broadcast::Broadcast,
        InternetControlMessageProtocolVersion4Representation::EchoReply { .. },
      ) => {
        let Ok(local) = self.version_4_address();

        match local {
          Some(address) => address,
          None => return Ok(None),
        }
      }
      (Unicast::Unicast, Unicast::Other, _, _) => return Ok(None),
    };
    let Ok(payload_len) = icmp_repr.buffer_len();
    let reply = InternetProtocolVersion4Representation {
      src_addr,
      dst_addr: ipv4_repr.src_addr,
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len,
      hop_limit: 64,
    };
    let Ok(packet) = Packet::new_ipv4(
      reply,
      InternetPayload::InternetControlMessageProtocolVersion4(icmp_repr),
    );
    Ok(Some(packet))
  }
}
