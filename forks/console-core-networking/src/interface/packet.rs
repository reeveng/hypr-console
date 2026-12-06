use crate::device::DeviceCapabilities;
use crate::wire::*;

#[allow(clippy::large_enum_variant)]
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
  #[must_use]
  pub(crate) fn new(ip_repr: InternetRepresentation, payload: InternetPayload<'p>) -> Self {
    match ip_repr {
      InternetRepresentation::InternetProtocolVersion4(header) => Self::new_ipv4(header, payload),
      InternetRepresentation::InternetProtocolVersion6(header) => Self::new_ipv6(header, payload),
    }
  }

  #[must_use]
  pub(crate) fn new_ipv4(
    ip_repr: InternetProtocolVersion4Representation,
    payload: InternetPayload<'p>,
  ) -> Self {
    Self::InternetProtocolVersion4(PacketV4 {
      header: ip_repr,
      payload,
    })
  }

  #[must_use]
  pub(crate) fn new_ipv6(
    ip_repr: InternetProtocolVersion6Representation,
    payload: InternetPayload<'p>,
  ) -> Self {
    Self::InternetProtocolVersion6(PacketV6 {
      header: ip_repr,
      payload,
    })
  }

  #[must_use]
  pub(crate) fn ip_repr(&self) -> InternetRepresentation {
    match self {
      Packet::InternetProtocolVersion4(p) => {
        InternetRepresentation::InternetProtocolVersion4(p.header)
      }
      Packet::InternetProtocolVersion6(p) => {
        InternetRepresentation::InternetProtocolVersion6(p.header)
      }
    }
  }

  #[must_use]
  pub(crate) fn payload(&self) -> &InternetPayload<'p> {
    match self {
      Packet::InternetProtocolVersion4(p) => &p.payload,
      Packet::InternetProtocolVersion6(p) => &p.payload,
    }
  }

  pub(crate) fn emit_payload(
    &self,
    _ip_repr: &InternetRepresentation,
    payload: &mut [u8],
    caps: &DeviceCapabilities,
  ) {
    match self.payload() {
      InternetPayload::InternetControlMessageProtocolVersion4(icmpv4_repr) => icmpv4_repr.emit(
        &mut InternetControlMessageProtocolVersion4Packet::new_unchecked(payload),
        &caps.checksum,
      ),
      InternetPayload::InternetControlMessageProtocolVersion6(icmpv6_repr) => {
        let ipv6_repr = match _ip_repr {
          InternetRepresentation::InternetProtocolVersion4(_) => unreachable!(),
          InternetRepresentation::InternetProtocolVersion6(repr) => repr,
        };

        icmpv6_repr.emit(
          &ipv6_repr.src_addr,
          &ipv6_repr.dst_addr,
          &mut InternetControlMessageProtocolVersion6Packet::new_unchecked(payload),
          &caps.checksum,
        )
      }

      InternetPayload::UserDatagramProtocol(udp_repr, inner_payload) => udp_repr.emit(
        &mut UserDatagramProtocolPacket::new_unchecked(payload),
        &_ip_repr.src_addr(),
        &_ip_repr.dst_addr(),
        inner_payload.len(),
        |buf| buf.copy_from_slice(inner_payload),
        &caps.checksum,
      ),
      &InternetPayload::TransmissionControlProtocol(mut tcp_repr) => {
        if let Some(max_burst_size) = caps.max_burst_size {
          let mut max_segment_size = caps.max_transmission_unit;
          max_segment_size -= _ip_repr.header_len();
          max_segment_size -= tcp_repr.header_len();

          let max_window_size = max_burst_size * max_segment_size;

          match {
            ::core::primitive::bool::then_some(
              <usize as ::core::convert::From<::core::primitive::u16>>::from(tcp_repr.window_len)
                > max_window_size,
              (),
            )
          } {
            ::core::option::Option::Some(()) => {
              tcp_repr.window_len = max_window_size as u16;
            }
            ::core::option::Option::None => {}
          }
        }

        tcp_repr.emit(
          &mut TransmissionControlProtocolPacket::new_unchecked(payload),
          &_ip_repr.src_addr(),
          &_ip_repr.dst_addr(),
          &caps.checksum,
        );
      }
    }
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

#[must_use]
pub(crate) fn icmp_reply_payload_len(len: usize, mtu: usize, header_len: usize) -> usize {
  len.min(mtu - header_len * 2 - 8)
}
