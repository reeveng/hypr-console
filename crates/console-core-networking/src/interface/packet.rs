use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use crate::device::DeviceCapabilities;
use crate::wire::*;

#[derive(Debug, PartialEq)]
pub(crate) enum EthernetPacket<'a> {
  AddressResolutionProtocol(AddressResolutionProtocolRepresentation),
  Internet(Packet<'a>),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Packet<'p> {
  InternetProtocolVersion4(PacketV4<'p>),
  InternetProtocolVersion6(PacketV6<'p>),
}

impl<'p> Packet<'p> {
  pub(crate) fn new(
    ip_repr: InternetRepresentation,
    payload: InternetPayload<'p>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(match ip_repr {
      InternetRepresentation::InternetProtocolVersion4(header) => {
        let Ok(packet) = Self::new_ipv4(header, payload);

        packet
      }
      InternetRepresentation::InternetProtocolVersion6(header) => {
        let Ok(packet) = Self::new_ipv6(header, payload);

        packet
      }
    })
  }

  pub(crate) fn new_ipv4(
    ip_repr: InternetProtocolVersion4Representation,
    payload: InternetPayload<'p>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self::InternetProtocolVersion4(PacketV4 {
      header: ip_repr,
      payload,
    }))
  }

  pub(crate) fn new_ipv6(
    ip_repr: InternetProtocolVersion6Representation,
    payload: InternetPayload<'p>,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self::InternetProtocolVersion6(PacketV6 {
      header: ip_repr,
      payload,
    }))
  }

  pub(crate) fn ip_repr(
    &self,
  ) -> core::result::Result<InternetRepresentation, console_core_never::Never> {
    Ok(match self {
      Packet::InternetProtocolVersion4(p) => {
        InternetRepresentation::InternetProtocolVersion4(p.header)
      }
      Packet::InternetProtocolVersion6(p) => {
        InternetRepresentation::InternetProtocolVersion6(p.header)
      }
    })
  }

  pub(crate) fn payload(
    &self,
  ) -> core::result::Result<&InternetPayload<'p>, console_core_never::Never> {
    Ok(match self {
      Packet::InternetProtocolVersion4(p) => &p.payload,
      Packet::InternetProtocolVersion6(p) => &p.payload,
    })
  }

  pub(crate) fn emit_payload(
    &self,
    _ip_repr: &InternetRepresentation,
    payload: &mut [u8],
    caps: &DeviceCapabilities,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(own_payload) = self.payload();

      match own_payload {
        InternetPayload::InternetControlMessageProtocolVersion4(icmpv4_repr) => {
          let Ok(mut internet_control_message_protocol_version4packet) =
            InternetControlMessageProtocolVersion4Packet::new_unchecked(payload);
          let Ok(emit) = icmpv4_repr.emit(
            &mut internet_control_message_protocol_version4packet,
            &caps.checksum,
          );

          emit
        }
        InternetPayload::InternetControlMessageProtocolVersion6(icmpv6_repr) => {
          let ipv6_repr = match _ip_repr {
            InternetRepresentation::InternetProtocolVersion4(_) => return Ok(()),
            InternetRepresentation::InternetProtocolVersion6(repr) => repr,
          };

          let Ok(mut internet_control_message_protocol_version6packet) =
            InternetControlMessageProtocolVersion6Packet::new_unchecked(payload);
          let Ok(emit) = icmpv6_repr.emit(
            &ipv6_repr.src_addr,
            &ipv6_repr.dst_addr,
            &mut internet_control_message_protocol_version6packet,
            &caps.checksum,
          );

          emit
        }

        InternetPayload::UserDatagramProtocol(udp_repr, inner_payload) => {
          let Ok(mut user_datagram_protocol_packet) =
            UserDatagramProtocolPacket::new_unchecked(payload);
          let Ok(src_addr) = _ip_repr.src_addr();
          let Ok(dst_addr) = _ip_repr.dst_addr();
          let Ok(emit) = udp_repr.emit(
            &mut user_datagram_protocol_packet,
            &src_addr,
            &dst_addr,
            {
              let Ok(length) =
                console_core_number_conversion::fitted::<_, u32>(inner_payload.len());
              length
            },
            |buf| {
              let Ok(()) = crate::slice_storage::copy(buf, inner_payload);
            },
            &caps.checksum,
          );

          emit
        }
        &InternetPayload::TransmissionControlProtocol(mut tcp_repr) => {
          match caps.max_burst_size {
            Some(max_burst_size) => {
              let Ok(ip_header) = _ip_repr.header_len();
              let Ok(tcp_header) = tcp_repr.header_len();
              let maximum = caps
                .max_transmission_unit
                .within_limits_subtract(ip_header)
                .within_limits_subtract(tcp_header)
                .within_limits_multiply(max_burst_size);
              let Ok(limit) = console_core_number_conversion::fitted::<_, u16>(maximum);
              tcp_repr.window_len = tcp_repr.window_len.min(limit);
            }
            None => {}
          }

          let Ok(mut transmission_control_protocol_packet) =
            TransmissionControlProtocolPacket::new_unchecked(payload);
          let Ok(src_addr) = _ip_repr.src_addr();
          let Ok(dst_addr) = _ip_repr.dst_addr();
          let Ok(()) = tcp_repr.emit(
            &mut transmission_control_protocol_packet,
            &src_addr,
            &dst_addr,
            &caps.checksum,
          );
        }
      }
    };

    Ok(())
  }
}

#[derive(Debug, PartialEq)]
pub(crate) struct PacketV4<'p> {
  header: InternetProtocolVersion4Representation,
  payload: InternetPayload<'p>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct PacketV6<'p> {
  pub(crate) header: InternetProtocolVersion6Representation,
  pub(crate) payload: InternetPayload<'p>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum InternetPayload<'p> {
  InternetControlMessageProtocolVersion4(
    InternetControlMessageProtocolVersion4Representation<'p>,
  ),
  InternetControlMessageProtocolVersion6(
    InternetControlMessageProtocolVersion6Representation<'p>,
  ),

  UserDatagramProtocol(UserDatagramProtocolRepresentation, &'p [u8]),
  TransmissionControlProtocol(TransmissionControlProtocolRepresentation<'p>),
}

pub(super) fn icmp_reply_payload_len(
  payload: &[u8],
  version: InternetVersion,
) -> core::result::Result<u32, console_core_never::Never> {
  let (mtu, header) = match version {
    InternetVersion::InternetProtocolVersion4 => (IPV4_MIN_MTU, IPV4_HEADER_LEN),
    InternetVersion::InternetProtocolVersion6 => (IPV6_MIN_MTU, IPV6_HEADER_LEN),
  };
  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
  let overhead = header.within_limits_multiply(2).within_limits_add(8);
  Ok(length.min(mtu.within_limits_subtract(overhead)))
}
