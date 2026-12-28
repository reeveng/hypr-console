use super::*;

use crate::socket::transmission_control_protocol::Socket;

impl Context {
  pub(crate) fn process_tcp<'frame>(
    &mut self,
    sockets: &mut SocketSet,
    handled_by_raw_socket: crate::explicit_answers::RawSocket,
    ip_repr: InternetRepresentation,
    ip_payload: &'frame [u8],
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    let Ok(src_addr) = ip_repr.src_addr();
    let Ok(dst_addr) = ip_repr.dst_addr();

    {
      let match_value = {
        let Ok(is_unspecified) = src_addr.is_unspecified();

        match crate::explicit_answers::Flag::from(matches!(
          is_unspecified,
          crate::explicit_answers::Specification::Unspecified
        )) {
          crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::Set,
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::from(matches!(
            {
              let Ok(explicit_value) = dst_addr.is_unspecified();
              explicit_value
            },
            crate::explicit_answers::Specification::Unspecified
          )),
        }
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Ok(None);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let tcp_packet = check!(TransmissionControlProtocolPacket::new_checked(ip_payload));
    let tcp_repr = check!(TransmissionControlProtocolRepresentation::parse(
      &tcp_packet,
      &src_addr,
      &dst_addr,
      &self.caps.checksum
    ));

    let Ok(items_mut) = sockets.items_mut();

    for tcp_socket in items_mut.flat_map(|i| Socket::downcast_mut(&mut i.socket)) {
      {
        let Ok(accepts) = tcp_socket.accepts(self, &ip_repr, &tcp_repr);

        match accepts {
          crate::explicit_answers::Acceptance::Accepted => {
            let Ok(process) = tcp_socket.process(self, &ip_repr, &tcp_repr);
            return Ok(
              process.map(|(internet_protocol, transmission_control_protocol)| {
                let Ok(packet) = Packet::new(
                  internet_protocol,
                  InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
                );

                packet
              }),
            );
          }
          crate::explicit_answers::Acceptance::Rejected => {}
        }
      }
    }

    Self::process_tcp_repr(handled_by_raw_socket, &ip_repr, tcp_repr)
  }

  fn process_tcp_repr<'frame>(
    handled_by_raw_socket: crate::explicit_answers::RawSocket,
    ip_repr: &InternetRepresentation,
    tcp_repr: TransmissionControlProtocolRepresentation<'_>,
  ) -> core::result::Result<Option<Packet<'frame>>, console_core_never::Never> {
    use crate::explicit_answers::{RawSocket, Specification};

    match (tcp_repr.control, handled_by_raw_socket) {
      (TransmissionControlProtocolControl::Rst, _) | (_, RawSocket::Handled) => return Ok(None),
      _ => {}
    }

    let Ok(destination) = ip_repr.dst_addr();
    let Ok(source) = ip_repr.src_addr();
    let Ok(destination_specification) = destination.is_unspecified();
    let Ok(source_specification) = source.is_unspecified();

    Ok(match (destination_specification, source_specification) {
      (Specification::Unspecified, _) | (_, Specification::Unspecified) => None,
      (Specification::Specified, Specification::Specified) => {
        let Ok((internet_protocol, transmission_control_protocol)) =
          transmission_control_protocol::Socket::rst_reply(ip_repr, &tcp_repr);
        let Ok(packet) = Packet::new(
          internet_protocol,
          InternetPayload::TransmissionControlProtocol(transmission_control_protocol),
        );

        Some(packet)
      }
    })
  }
}
