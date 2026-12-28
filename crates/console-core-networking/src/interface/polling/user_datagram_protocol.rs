use super::*;

impl Context {
  pub(super) fn process_udp<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    handled_by_raw_socket: crate::explicit_answers::RawSocket,
    ip_repr: InternetRepresentation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let Ok(ip_repr_src_addr) = ip_repr.src_addr();
    let Ok(ip_repr_dst_addr) = ip_repr.dst_addr();
    let (src_addr, dst_addr) = (ip_repr_src_addr, ip_repr_dst_addr);
    let udp_packet = check!(UserDatagramProtocolPacket::new_checked(ip_payload));
    let udp_repr = check!(UserDatagramProtocolRepresentation::parse(
      &udp_packet,
      &src_addr,
      &dst_addr,
      &self.caps.checksum
    ));

    let Ok(items_mut) = sockets.items_mut();

    for udp_socket in items_mut
      .flat_map(|i| crate::socket::user_datagram_protocol::Socket::downcast_mut(&mut i.socket))
    {
      {
        let Ok(accepts) = udp_socket.accepts(self, &ip_repr, &udp_repr);

        match accepts {
          crate::explicit_answers::Acceptance::Accepted => {
            let Ok(payload) = udp_packet.payload();
            let Ok(()) = udp_socket.process(self, meta, &ip_repr, &udp_repr, payload);
            return Ok(None);
          }
          crate::explicit_answers::Acceptance::Rejected => {}
        }
      }
    }

    self.process_ip_repr(handled_by_raw_socket, ip_repr, ip_payload)
  }

  fn process_ip_repr<'frame>(
    &mut self,
    handled_by_raw_socket: crate::explicit_answers::RawSocket,
    ip_repr: InternetRepresentation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    Ok(match ip_repr {
      InternetRepresentation::InternetProtocolVersion4(_)
        if matches!(
          handled_by_raw_socket,
          crate::explicit_answers::RawSocket::Handled
        ) =>
      {
        None
      }
      InternetRepresentation::InternetProtocolVersion6(_)
        if matches!(
          handled_by_raw_socket,
          crate::explicit_answers::RawSocket::Handled
        ) =>
      {
        None
      }
      InternetRepresentation::InternetProtocolVersion4(ipv4_repr) => {
        let Ok(payload_len) =
          icmp_reply_payload_len(ip_payload, InternetVersion::InternetProtocolVersion4);
        let icmpv4_reply_repr =
          InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
            header: ipv4_repr,
            data: {
              let Ok(part) = crate::slice_storage::region(ip_payload, 0..payload_len);
              part
            },
          };
        let Ok(icmpv4_reply) = self.icmpv4_reply(ipv4_repr, icmpv4_reply_repr);

        icmpv4_reply
      }
      InternetRepresentation::InternetProtocolVersion6(ipv6_repr) => {
        let Ok(payload_len) =
          icmp_reply_payload_len(ip_payload, InternetVersion::InternetProtocolVersion6);
        let icmpv6_reply_repr =
          InternetControlMessageProtocolVersion6Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion6DstUnreachable::PortUnreachable,
            header: ipv6_repr,
            data: {
              let Ok(part) = crate::slice_storage::region(ip_payload, 0..payload_len);
              part
            },
          };
        let Ok(icmpv6_reply) = self.icmpv6_reply(ipv6_repr, icmpv6_reply_repr);

        icmpv6_reply
      }
    })
  }
}
