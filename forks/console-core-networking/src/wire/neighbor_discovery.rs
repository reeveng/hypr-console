use crate::network_byte_order::NetworkEndian;

use super::{Error, Result};
use crate::time::Duration;
use crate::wire::InternetProtocolVersion6Address;
use crate::wire::RawHardwareAddress;
use crate::wire::internet_control_message_protocol_version_6::{Message, Packet, field};
use crate::wire::{NeighborDiscoveryOption, NeighborDiscoveryOptionRepresentation};
use crate::wire::{NeighborDiscoveryPrefixInformation, NeighborDiscoveryRedirectedHeader};

wire_flags! {

    pub struct RouterFlags {
        const MANAGED = 0b10000000;
        const OTHER   = 0b01000000;
    }
}

wire_flags! {

    pub struct NeighborFlags {
        const ROUTER    = 0b10000000;
        const SOLICITED = 0b01000000;
        const OVERRIDE  = 0b00100000;
    }
}

/// Getters for the Router Advertisement message header.
/// See [RFC 4861 § 4.2].
///
/// [RFC 4861 § 4.2]: https://tools.ietf.org/html/rfc4861#section-4.2
impl<T: AsRef<[u8]>> Packet<T> {
  /// Return the current hop limit field.
  #[inline]
  #[must_use]
  pub fn current_hop_limit(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::CUR_HOP_LIMIT]
  }

  /// Return the Router Advertisement flags.
  #[inline]
  #[must_use]
  pub fn router_flags(&self) -> RouterFlags {
    let data = self.buffer.as_ref();
    RouterFlags::from_bits_truncate(data[field::ROUTER_FLAGS])
  }

  /// Return the router lifetime field.
  #[inline]
  #[must_use]
  pub fn router_lifetime(&self) -> Duration {
    let data = self.buffer.as_ref();
    Duration::from_secs(
      <u64 as ::core::convert::From<::core::primitive::u16>>::from(NetworkEndian::read_u16(
        &data[field::ROUTER_LT],
      )),
    )
  }

  /// Return the reachable time field.
  #[inline]
  #[must_use]
  pub fn reachable_time(&self) -> Duration {
    let data = self.buffer.as_ref();
    Duration::from_millis(
      <u64 as ::core::convert::From<::core::primitive::u32>>::from(NetworkEndian::read_u32(
        &data[field::REACHABLE_TM],
      )),
    )
  }

  /// Return the retransmit time field.
  #[inline]
  #[must_use]
  pub fn retrans_time(&self) -> Duration {
    let data = self.buffer.as_ref();
    Duration::from_millis(
      <u64 as ::core::convert::From<::core::primitive::u32>>::from(NetworkEndian::read_u32(
        &data[field::RETRANS_TM],
      )),
    )
  }
}

/// Common getters for the [Neighbor Solicitation], [Neighbor Advertisement], and
/// [Redirect] message types.
///
/// [Neighbor Solicitation]: https://tools.ietf.org/html/rfc4861#section-4.3
/// [Neighbor Advertisement]: https://tools.ietf.org/html/rfc4861#section-4.4
/// [Redirect]: https://tools.ietf.org/html/rfc4861#section-4.5
impl<T: AsRef<[u8]>> Packet<T> {
  /// Return the target address field.
  #[inline]
  #[must_use]
  pub fn target_addr(&self) -> InternetProtocolVersion6Address {
    let data = self.buffer.as_ref();
    InternetProtocolVersion6Address::from_octets(data[field::TARGET_ADDR].try_into().unwrap())
  }
}

/// Getters for the Neighbor Solicitation message header.
/// See [RFC 4861 § 4.3].
///
/// [RFC 4861 § 4.3]: https://tools.ietf.org/html/rfc4861#section-4.3
impl<T: AsRef<[u8]>> Packet<T> {
  /// Return the Neighbor Solicitation flags.
  #[inline]
  #[must_use]
  pub fn neighbor_flags(&self) -> NeighborFlags {
    let data = self.buffer.as_ref();
    NeighborFlags::from_bits_truncate(data[field::NEIGH_FLAGS])
  }
}

/// Getters for the Redirect message header.
/// See [RFC 4861 § 4.5].
///
/// [RFC 4861 § 4.5]: https://tools.ietf.org/html/rfc4861#section-4.5
impl<T: AsRef<[u8]>> Packet<T> {
  /// Return the destination address field.
  #[inline]
  #[must_use]
  pub fn dest_addr(&self) -> InternetProtocolVersion6Address {
    let data = self.buffer.as_ref();
    InternetProtocolVersion6Address::from_octets(data[field::DEST_ADDR].try_into().unwrap())
  }
}

/// Setters for the Router Advertisement message header.
/// See [RFC 4861 § 4.2].
///
/// [RFC 4861 § 4.2]: https://tools.ietf.org/html/rfc4861#section-4.2
impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the current hop limit field.
  #[inline]
  pub fn set_current_hop_limit(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::CUR_HOP_LIMIT] = value;
  }

  /// Set the Router Advertisement flags.
  #[inline]
  pub fn set_router_flags(&mut self, flags: RouterFlags) {
    self.buffer.as_mut()[field::ROUTER_FLAGS] = flags.bits();
  }

  /// Set the router lifetime field.
  #[inline]
  pub fn set_router_lifetime(&mut self, value: Duration) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::ROUTER_LT], value.secs() as u16);
  }

  /// Set the reachable time field.
  #[inline]
  pub fn set_reachable_time(&mut self, value: Duration) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::REACHABLE_TM], value.total_millis() as u32);
  }

  /// Set the retransmit time field.
  #[inline]
  pub fn set_retrans_time(&mut self, value: Duration) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::RETRANS_TM], value.total_millis() as u32);
  }
}

/// Common setters for the [Neighbor Solicitation], [Neighbor Advertisement], and
/// [Redirect] message types.
///
/// [Neighbor Solicitation]: https://tools.ietf.org/html/rfc4861#section-4.3
/// [Neighbor Advertisement]: https://tools.ietf.org/html/rfc4861#section-4.4
/// [Redirect]: https://tools.ietf.org/html/rfc4861#section-4.5
impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the target address field.
  #[inline]
  pub fn set_target_addr(&mut self, value: InternetProtocolVersion6Address) {
    let data = self.buffer.as_mut();
    data[field::TARGET_ADDR].copy_from_slice(&value.octets());
  }
}

/// Setters for the Neighbor Solicitation message header.
/// See [RFC 4861 § 4.3].
///
/// [RFC 4861 § 4.3]: https://tools.ietf.org/html/rfc4861#section-4.3
impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the Neighbor Solicitation flags.
  #[inline]
  pub fn set_neighbor_flags(&mut self, flags: NeighborFlags) {
    self.buffer.as_mut()[field::NEIGH_FLAGS] = flags.bits();
  }
}

/// Setters for the Redirect message header.
/// See [RFC 4861 § 4.5].
///
/// [RFC 4861 § 4.5]: https://tools.ietf.org/html/rfc4861#section-4.5
impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the destination address field.
  #[inline]
  pub fn set_dest_addr(&mut self, value: InternetProtocolVersion6Address) {
    let data = self.buffer.as_mut();
    data[field::DEST_ADDR].copy_from_slice(&value.octets());
  }
}

/// A high-level representation of an Neighbor Discovery packet header.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Representation<'a> {
  RouterSolicit {
    lladdr: Option<RawHardwareAddress>,
  },
  RouterAdvert {
    hop_limit: u8,
    flags: RouterFlags,
    router_lifetime: Duration,
    reachable_time: Duration,
    retrans_time: Duration,
    lladdr: Option<RawHardwareAddress>,
    mtu: Option<u32>,
    prefix_info: Option<NeighborDiscoveryPrefixInformation>,
  },
  NeighborSolicit {
    target_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
  },
  NeighborAdvert {
    flags: NeighborFlags,
    target_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
  },
  Redirect {
    target_addr: InternetProtocolVersion6Address,
    dest_addr: InternetProtocolVersion6Address,
    lladdr: Option<RawHardwareAddress>,
    redirected_hdr: Option<NeighborDiscoveryRedirectedHeader<'a>>,
  },
}

impl<'a> Representation<'a> {
  /// Parse an NDISC packet and return a high-level representation of the
  /// packet.
  #[allow(clippy::single_match)]
  pub fn parse<T>(packet: &Packet<&'a T>) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    let (mut src_ll_addr, mut mtu, mut prefix_info, mut target_ll_addr, mut redirected_hdr) =
      (None, None, None, None, None);

    let mut offset = 0;

    while packet.payload().len() > offset {
      let pkt = NeighborDiscoveryOption::new_checked(&packet.payload()[offset..])?;

      match NeighborDiscoveryOptionRepresentation::parse(&pkt) {
        Ok(opt) => match opt {
          NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr) => {
            src_ll_addr = Some(addr)
          }
          NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(addr) => {
            target_ll_addr = Some(addr)
          }
          NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix) => {
            prefix_info = Some(prefix)
          }
          NeighborDiscoveryOptionRepresentation::RedirectedHeader(redirect) => {
            redirected_hdr = Some(redirect)
          }
          NeighborDiscoveryOptionRepresentation::Mtu(m) => mtu = Some(m),
          NeighborDiscoveryOptionRepresentation::Unknown { .. } => {}
        },
        ::core::result::Result::Err(_) => {}
      }

      let len = ::core::primitive::usize::wrapping_mul(
        <usize as ::core::convert::From<::core::primitive::u8>>::from(pkt.data_len()),
        8,
      );

      match len {
        0 => {
          return Err(Error);
        }
        _ => {}
      }

      offset += len;
    }

    match packet.msg_type() {
      Message::RouterSolicit => Ok(Representation::RouterSolicit {
        lladdr: src_ll_addr,
      }),
      Message::RouterAdvert => Ok(Representation::RouterAdvert {
        hop_limit: packet.current_hop_limit(),
        flags: packet.router_flags(),
        router_lifetime: packet.router_lifetime(),
        reachable_time: packet.reachable_time(),
        retrans_time: packet.retrans_time(),
        lladdr: src_ll_addr,
        mtu,
        prefix_info,
      }),
      Message::NeighborSolicit => Ok(Representation::NeighborSolicit {
        target_addr: packet.target_addr(),
        lladdr: src_ll_addr,
      }),
      Message::NeighborAdvert => Ok(Representation::NeighborAdvert {
        flags: packet.neighbor_flags(),
        target_addr: packet.target_addr(),
        lladdr: target_ll_addr,
      }),
      Message::Redirect => Ok(Representation::Redirect {
        target_addr: packet.target_addr(),
        dest_addr: packet.dest_addr(),

        lladdr: target_ll_addr,
        redirected_hdr,
      }),
      _ => Err(Error),
    }
  }

  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    match self {
      &Representation::RouterSolicit { lladdr } => match lladdr {
        Some(addr) => {
          field::UNUSED.end + {
            NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr).buffer_len()
          }
        }
        None => field::UNUSED.end,
      },
      &Representation::RouterAdvert {
        lladdr,
        mtu,
        prefix_info,
        ..
      } => {
        let mut offset = 0;

        match lladdr {
          Some(lladdr_2) => {
            offset +=
              NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_2).buffer_len();
          }
          ::core::option::Option::None => {}
        }

        match mtu {
          Some(mtu_2) => {
            offset += NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).buffer_len();
          }
          ::core::option::Option::None => {}
        }

        match prefix_info {
          Some(prefix_info_2) => {
            offset += NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix_info_2)
              .buffer_len();
          }
          ::core::option::Option::None => {}
        }

        field::RETRANS_TM.end + offset
      }
      &Representation::NeighborSolicit { lladdr, .. }
      | &Representation::NeighborAdvert { lladdr, .. } => {
        let mut offset = field::TARGET_ADDR.end;

        match lladdr {
          Some(lladdr_3) => {
            offset +=
              NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_3).buffer_len();
          }
          ::core::option::Option::None => {}
        }

        offset
      }
      &Representation::Redirect {
        lladdr,
        redirected_hdr,
        ..
      } => {
        let mut offset = field::DEST_ADDR.end;

        match lladdr {
          Some(lladdr_4) => {
            offset +=
              NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_4).buffer_len();
          }
          ::core::option::Option::None => {}
        }

        match redirected_hdr {
          Some(NeighborDiscoveryRedirectedHeader { header, data }) => {
            offset += NeighborDiscoveryOptionRepresentation::RedirectedHeader(
              NeighborDiscoveryRedirectedHeader { header, data },
            )
            .buffer_len();
          }
          ::core::option::Option::None => {}
        }

        offset
      }
    }
  }

  pub fn emit<T>(&self, packet: &mut Packet<&mut T>)
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match *self {
      Representation::RouterSolicit { lladdr } => {
        packet.set_msg_type(Message::RouterSolicit);
        packet.set_msg_code(0);
        packet.clear_reserved();

        match lladdr {
          Some(lladdr_2) => {
            let mut opt_pkt = NeighborDiscoveryOption::new_unchecked(packet.payload_mut());
            NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_2)
              .emit(&mut opt_pkt);
          }
          ::core::option::Option::None => {}
        }
      }

      Representation::RouterAdvert {
        hop_limit,
        flags,
        router_lifetime,
        reachable_time,
        retrans_time,
        lladdr,
        mtu,
        prefix_info,
      } => {
        packet.set_msg_type(Message::RouterAdvert);
        packet.set_msg_code(0);
        packet.set_current_hop_limit(hop_limit);
        packet.set_router_flags(flags);
        packet.set_router_lifetime(router_lifetime);
        packet.set_reachable_time(reachable_time);
        packet.set_retrans_time(retrans_time);
        let mut offset = 0;

        match lladdr {
          Some(lladdr_3) => {
            let mut opt_pkt = NeighborDiscoveryOption::new_unchecked(packet.payload_mut());
            let opt = NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_3);
            opt.emit(&mut opt_pkt);
            offset += opt.buffer_len();
          }
          ::core::option::Option::None => {}
        }

        match mtu {
          Some(mtu_2) => {
            let mut opt_pkt =
              NeighborDiscoveryOption::new_unchecked(&mut packet.payload_mut()[offset..]);
            NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).emit(&mut opt_pkt);
            offset += NeighborDiscoveryOptionRepresentation::Mtu(mtu_2).buffer_len();
          }
          ::core::option::Option::None => {}
        }

        match prefix_info {
          Some(prefix_info_2) => {
            let mut opt_pkt =
              NeighborDiscoveryOption::new_unchecked(&mut packet.payload_mut()[offset..]);
            NeighborDiscoveryOptionRepresentation::PrefixInformation(prefix_info_2)
              .emit(&mut opt_pkt)
          }
          ::core::option::Option::None => {}
        }
      }

      Representation::NeighborSolicit {
        target_addr,
        lladdr,
      } => {
        packet.set_msg_type(Message::NeighborSolicit);
        packet.set_msg_code(0);
        packet.clear_reserved();
        packet.set_target_addr(target_addr);

        match lladdr {
          Some(lladdr_4) => {
            let mut opt_pkt = NeighborDiscoveryOption::new_unchecked(packet.payload_mut());
            NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(lladdr_4)
              .emit(&mut opt_pkt);
          }
          ::core::option::Option::None => {}
        }
      }

      Representation::NeighborAdvert {
        flags,
        target_addr,
        lladdr,
      } => {
        packet.set_msg_type(Message::NeighborAdvert);
        packet.set_msg_code(0);
        packet.clear_reserved();
        packet.set_neighbor_flags(flags);
        packet.set_target_addr(target_addr);

        match lladdr {
          Some(lladdr_5) => {
            let mut opt_pkt = NeighborDiscoveryOption::new_unchecked(packet.payload_mut());
            NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_5)
              .emit(&mut opt_pkt);
          }
          ::core::option::Option::None => {}
        }
      }

      Representation::Redirect {
        target_addr,
        dest_addr,
        lladdr,
        redirected_hdr,
      } => {
        packet.set_msg_type(Message::Redirect);
        packet.set_msg_code(0);
        packet.clear_reserved();
        packet.set_target_addr(target_addr);
        packet.set_dest_addr(dest_addr);
        let offset = match lladdr {
          Some(lladdr_6) => {
            let mut opt_pkt = NeighborDiscoveryOption::new_unchecked(packet.payload_mut());
            NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_6)
              .emit(&mut opt_pkt);
            NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(lladdr_6).buffer_len()
          }
          None => 0,
        };

        match redirected_hdr {
          Some(redirected_hdr_2) => {
            let mut opt_pkt =
              NeighborDiscoveryOption::new_unchecked(&mut packet.payload_mut()[offset..]);
            NeighborDiscoveryOptionRepresentation::RedirectedHeader(redirected_hdr_2)
              .emit(&mut opt_pkt);
          }
          ::core::option::Option::None => {}
        }
      }
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::device::ChecksumCapabilities;
  use crate::wire::EthernetAddress;
  use crate::wire::InternetControlMessageProtocolVersion6Representation;

  const MOCK_IP_ADDR_1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  const MOCK_IP_ADDR_2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);

  static ROUTER_ADVERT_BYTES: [u8; 24] = [
    0x86, 0x00, 0xa9, 0xde, 0x40, 0x80, 0x03, 0x84, 0x00, 0x00, 0x03, 0x84, 0x00, 0x00, 0x03,
    0x84, 0x01, 0x01, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56,
  ];
  static SOURCE_LINK_LAYER_OPT: [u8; 8] = [0x01, 0x01, 0x52, 0x54, 0x00, 0x12, 0x34, 0x56];

  #[must_use]
  fn create_repr<'a>() -> InternetControlMessageProtocolVersion6Representation<'a> {
    InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
      Representation::RouterAdvert {
        hop_limit: 64,
        flags: RouterFlags::MANAGED,
        router_lifetime: Duration::from_secs(900),
        reachable_time: Duration::from_millis(900),
        retrans_time: Duration::from_millis(900),
        lladdr: Some(<crate::wire::RawHardwareAddress as ::core::convert::From<
          crate::wire::ethernet::Address,
        >>::from(EthernetAddress([
          0x52, 0x54, 0x00, 0x12, 0x34, 0x56,
        ]))),
        mtu: None,
        prefix_info: None,
      },
    )
  }

  #[test]
  fn test_router_advert_deconstruct() {
    let packet =
      Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES));
    assert_eq!(packet.msg_type(), Message::RouterAdvert);
    assert_eq!(packet.msg_code(), 0);
    assert_eq!(packet.current_hop_limit(), 64);
    assert_eq!(packet.router_flags(), RouterFlags::MANAGED);
    assert_eq!(packet.router_lifetime(), Duration::from_secs(900));
    assert_eq!(packet.reachable_time(), Duration::from_millis(900));
    assert_eq!(packet.retrans_time(), Duration::from_millis(900));
    assert_eq!(
      packet.payload(),
      ::core::convert::AsRef::<[_]>::as_ref(&SOURCE_LINK_LAYER_OPT)
    );
  }

  #[test]
  fn test_router_advert_construct() {
    let mut bytes = vec![0x0; 24];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::RouterAdvert);
    packet.set_msg_code(0);
    packet.set_current_hop_limit(64);
    packet.set_router_flags(RouterFlags::MANAGED);
    packet.set_router_lifetime(Duration::from_secs(900));
    packet.set_reachable_time(Duration::from_millis(900));
    packet.set_retrans_time(Duration::from_millis(900));
    packet
      .payload_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(
        &SOURCE_LINK_LAYER_OPT,
      ));
    packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES)
    );
  }

  #[test]
  fn test_router_advert_repr_parse() {
    let packet =
      Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES));
    assert_eq!(
      InternetControlMessageProtocolVersion6Representation::parse(
        &MOCK_IP_ADDR_1,
        &MOCK_IP_ADDR_2,
        &packet,
        &ChecksumCapabilities::default()
      )
      .unwrap(),
      create_repr()
    );
  }

  #[test]
  fn test_router_advert_repr_emit() {
    let mut bytes = [0x2a; 24];
    let mut packet = Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    create_repr().emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&ROUTER_ADVERT_BYTES)
    );
  }

  #[test]
  fn test_redirect_lladdr_roundtrip() {
    let lladdr = <crate::wire::RawHardwareAddress as ::core::convert::From<
      crate::wire::ethernet::Address,
    >>::from(EthernetAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]));
    let repr = InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
      Representation::Redirect {
        target_addr: MOCK_IP_ADDR_1,
        dest_addr: MOCK_IP_ADDR_2,
        lladdr: Some(lladdr),
        redirected_hdr: None,
      },
    );

    let mut bytes = vec![0u8; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(::core::convert::AsMut::<[_]>::as_mut(&mut bytes));
    repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );

    let packet_2 = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&bytes));
    let parsed = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet_2,
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(parsed, repr);
  }
}
