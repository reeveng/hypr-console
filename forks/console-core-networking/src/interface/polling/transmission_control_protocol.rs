use super::*;

use crate::socket::transmission_control_protocol::Socket;

impl InterfaceInner {
  pub(crate) fn process_tcp<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    handled_by_raw_socket: bool,
    ip_repr: InternetRepresentation,
    ip_payload: &'frame [u8],
  ) -> Option<Packet<'frame>> {
    let (src_addr, dst_addr) = (ip_repr.src_addr(), ip_repr.dst_addr());

    match {
      ::core::primitive::bool::then_some(
        src_addr.is_unspecified() || dst_addr.is_unspecified(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return None;
      }
      ::core::option::Option::None => {}
    }

    let tcp_packet = check!(TransmissionControlProtocolPacket::new_checked(ip_payload));
    let tcp_repr = check!(TransmissionControlProtocolRepresentation::parse(
      &tcp_packet,
      &src_addr,
      &dst_addr,
      &self.caps.checksum
    ));

    for tcp_socket in sockets
      .items_mut()
      .filter_map(|i| Socket::downcast_mut(&mut i.socket))
    {
      match {
        ::core::primitive::bool::then_some(tcp_socket.accepts(self, &ip_repr, &tcp_repr), ())
      } {
        ::core::option::Option::Some(()) => {
          return tcp_socket.process(self, &ip_repr, &tcp_repr).map(
            |(internet_protocol, transmission_control_protocol)| {
              Packet::new(
                internet_protocol,
                InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
              )
            },
          );
        }
        ::core::option::Option::None => {}
      }
    }

    match {
      ::core::primitive::bool::then_some(
        tcp_repr.control == TransmissionControlProtocolControl::Rst
          || ip_repr.dst_addr().is_unspecified()
          || ip_repr.src_addr().is_unspecified()
          || handled_by_raw_socket,
        (),
      )
    } {
      ::core::option::Option::Some(()) => None,
      ::core::option::Option::None => {
        let (internet_protocol, transmission_control_protocol) =
          transmission_control_protocol::Socket::rst_reply(&ip_repr, &tcp_repr);
        Some(Packet::new(
          internet_protocol,
          InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
        ))
      }
    }
  }
}
