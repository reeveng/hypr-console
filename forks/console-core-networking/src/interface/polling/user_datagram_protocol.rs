use super::*;

use crate::socket::user_datagram_protocol::Socket as UserDatagramProtocolSocket;

impl InterfaceInner {
  pub(super) fn process_udp<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    meta: DevicePacketMetadata,
    handled_by_raw_socket: bool,
    ip_repr: InternetRepresentation,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    let (src_addr, dst_addr) = (ip_repr.src_addr(), ip_repr.dst_addr());
    let udp_packet = check!(UserDatagramProtocolPacket::new_checked(ip_payload));
    let udp_repr = check!(UserDatagramProtocolRepresentation::parse(
      &udp_packet,
      &src_addr,
      &dst_addr,
      &self.caps.checksum
    ));

    for udp_socket in sockets
      .items_mut()
      .filter_map(|i| UserDatagramProtocolSocket::downcast_mut(&mut i.socket))
    {
      match {
        ::core::primitive::bool::then_some(udp_socket.accepts(self, &ip_repr, &udp_repr), ())
      } {
        ::core::option::Option::Some(()) => {
          udp_socket.process(self, meta, &ip_repr, &udp_repr, udp_packet.payload());
          return None;
        }
        ::core::option::Option::None => {}
      }
    }

    match ip_repr {
      InternetRepresentation::InternetProtocolVersion4(_) if handled_by_raw_socket => None,
      InternetRepresentation::InternetProtocolVersion6(_) if handled_by_raw_socket => None,
      InternetRepresentation::InternetProtocolVersion4(ipv4_repr) => {
        let payload_len =
          icmp_reply_payload_len(ip_payload.len(), IPV4_MIN_MTU, ipv4_repr.buffer_len());
        let icmpv4_reply_repr =
          InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable,
            header: ipv4_repr,
            data: &ip_payload[0..payload_len],
          };
        self.icmpv4_reply(ipv4_repr, icmpv4_reply_repr)
      }
      InternetRepresentation::InternetProtocolVersion6(ipv6_repr) => {
        let payload_len =
          icmp_reply_payload_len(ip_payload.len(), IPV6_MIN_MTU, ipv6_repr.buffer_len());
        let icmpv6_reply_repr =
          InternetControlMessageProtocolVersion6Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion6DstUnreachable::PortUnreachable,
            header: ipv6_repr,
            data: &ip_payload[0..payload_len],
          };
        self.icmpv6_reply(ipv6_repr, icmpv6_reply_repr)
      }
    }
  }
}
