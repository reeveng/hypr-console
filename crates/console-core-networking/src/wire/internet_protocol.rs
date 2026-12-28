use core::convert::From;
use core::fmt;

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::{
  InternetProtocolVersion4Address, InternetProtocolVersion4AddressExt,
  InternetProtocolVersion4Packet, InternetProtocolVersion4Representation,
  InternetProtocolVersion4Subnet,
};
use crate::wire::{
  InternetProtocolVersion6Address, InternetProtocolVersion6AddressExt,
  InternetProtocolVersion6Packet, InternetProtocolVersion6Representation,
  InternetProtocolVersion6Subnet,
};

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum InternetVersion {
  InternetProtocolVersion4,
  InternetProtocolVersion6,
}

impl InternetVersion {
  pub const fn of_packet(data: &[u8]) -> Result<InternetVersion> {
    match match data.first() {
      Some(byte) => byte.wrapping_shr(4),
      None => return Err(Error),
    } {
      4 => Ok(InternetVersion::InternetProtocolVersion4),
      6 => Ok(InternetVersion::InternetProtocolVersion6),
      _ => Err(Error),
    }
  }
}

impl fmt::Display for InternetVersion {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetVersion::InternetProtocolVersion4 => write!(f, "IPv4"),
      InternetVersion::InternetProtocolVersion6 => write!(f, "IPv6"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetProtocol(u8) {
        HopByHop  = 0x00,
        InternetControlMessageProtocol      = 0x01,
        InternetGroupManagementProtocol      = 0x02,
        TransmissionControlProtocol       = 0x06,
        UserDatagramProtocol       = 0x11,
        InternetProtocolVersion6Route = 0x2b,
        InternetProtocolVersion6Frag  = 0x2c,
        InternetSecEsp  = 0x32,
        InternetSecAh   = 0x33,
        InternetControlMessageProtocolVersion6    = 0x3a,
        InternetProtocolVersion6NoNxt = 0x3b,
        InternetProtocolVersion6Opts  = 0x3c
    }
}

impl fmt::Display for InternetProtocol {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetProtocol::HopByHop => write!(f, "Hop-by-Hop"),
      InternetProtocol::InternetControlMessageProtocol => write!(f, "ICMP"),
      InternetProtocol::InternetGroupManagementProtocol => write!(f, "IGMP"),
      InternetProtocol::TransmissionControlProtocol => write!(f, "TCP"),
      InternetProtocol::UserDatagramProtocol => write!(f, "UDP"),
      InternetProtocol::InternetProtocolVersion6Route => write!(f, "IPv6-Route"),
      InternetProtocol::InternetProtocolVersion6Frag => write!(f, "IPv6-Frag"),
      InternetProtocol::InternetSecEsp => write!(f, "IPsec-ESP"),
      InternetProtocol::InternetSecAh => write!(f, "IPsec-AH"),
      InternetProtocol::InternetControlMessageProtocolVersion6 => write!(f, "ICMPv6"),
      InternetProtocol::InternetProtocolVersion6NoNxt => write!(f, "IPv6-NoNxt"),
      InternetProtocol::InternetProtocolVersion6Opts => write!(f, "IPv6-Opts"),
      InternetProtocol::Unknown(id) => write!(f, "0x{id:02x}"),
    }
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum InternetAddress {
  InternetProtocolVersion4(InternetProtocolVersion4Address),
  InternetProtocolVersion6(InternetProtocolVersion6Address),
}

impl InternetAddress {
  pub const fn v4(octets: [u8; 4]) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self::InternetProtocolVersion4(
      InternetProtocolVersion4Address::from_octets(octets),
    ))
  }

  pub const fn v6(segments: [u16; 8]) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self::InternetProtocolVersion6(
      InternetProtocolVersion6Address::from_segments(segments),
    ))
  }

  pub const fn version(
    &self,
  ) -> core::result::Result<InternetVersion, console_core_never::Never> {
    Ok(match self {
      InternetAddress::InternetProtocolVersion4(_) => InternetVersion::InternetProtocolVersion4,
      InternetAddress::InternetProtocolVersion6(_) => InternetVersion::InternetProtocolVersion6,
    })
  }

  pub fn is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    Ok(crate::explicit_answers::Unicast::from({
      match self {
        InternetAddress::InternetProtocolVersion4(addr) => {
          let Ok(unicast) = addr.x_is_unicast();

          matches!(unicast, crate::explicit_answers::Unicast::Unicast)
        }
        InternetAddress::InternetProtocolVersion6(addr) => {
          let Ok(unicast) = addr.x_is_unicast();

          matches!(unicast, crate::explicit_answers::Unicast::Unicast)
        }
      }
    }))
  }

  pub fn is_multicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Multicast, console_core_never::Never> {
    Ok(crate::explicit_answers::Multicast::from({
      match self {
        InternetAddress::InternetProtocolVersion4(addr) => addr.is_multicast(),
        InternetAddress::InternetProtocolVersion6(addr) => addr.is_multicast(),
      }
    }))
  }

  pub fn is_broadcast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Broadcast, console_core_never::Never> {
    Ok(crate::explicit_answers::Broadcast::from({
      match self {
        InternetAddress::InternetProtocolVersion4(addr) => addr.is_broadcast(),
        InternetAddress::InternetProtocolVersion6(_) => false,
      }
    }))
  }

  pub fn is_unspecified(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Specification, console_core_never::Never> {
    Ok(crate::explicit_answers::Specification::from({
      match self {
        InternetAddress::InternetProtocolVersion4(addr) => addr.is_unspecified(),
        InternetAddress::InternetProtocolVersion6(addr) => addr.is_unspecified(),
      }
    }))
  }

  pub fn prefix_len(&self) -> core::result::Result<Option<u8>, console_core_never::Never> {
    Ok(match self {
      InternetAddress::InternetProtocolVersion4(addr) => addr.prefix_len(),
      InternetAddress::InternetProtocolVersion6(addr) => addr.prefix_len(),
    })
  }
}

impl From<::core::net::IpAddr> for InternetAddress {
  fn from(x: ::core::net::IpAddr) -> InternetAddress {
    match x {
      ::core::net::IpAddr::V4(internet_protocol_version_4) => {
        InternetAddress::InternetProtocolVersion4(internet_protocol_version_4)
      }
      ::core::net::IpAddr::V6(internet_protocol_version_6) => {
        InternetAddress::InternetProtocolVersion6(internet_protocol_version_6)
      }
    }
  }
}

impl From<InternetAddress> for ::core::net::IpAddr {
  fn from(x: InternetAddress) -> ::core::net::IpAddr {
    match x {
      InternetAddress::InternetProtocolVersion4(internet_protocol_version_4) => {
        ::core::net::IpAddr::V4(internet_protocol_version_4)
      }
      InternetAddress::InternetProtocolVersion6(internet_protocol_version_6) => {
        ::core::net::IpAddr::V6(internet_protocol_version_6)
      }
    }
  }
}

impl From<InternetProtocolVersion4Address> for InternetAddress {
  fn from(internet_protocol_version_4: InternetProtocolVersion4Address) -> InternetAddress {
    InternetAddress::InternetProtocolVersion4(internet_protocol_version_4)
  }
}

impl From<InternetProtocolVersion6Address> for InternetAddress {
  fn from(addr: InternetProtocolVersion6Address) -> Self {
    InternetAddress::InternetProtocolVersion6(addr)
  }
}

impl fmt::Display for InternetAddress {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetAddress::InternetProtocolVersion4(addr) => write!(f, "{addr}"),
      InternetAddress::InternetProtocolVersion6(addr) => write!(f, "{addr}"),
    }
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum InternetSubnet {
  InternetProtocolVersion4(InternetProtocolVersion4Subnet),
  InternetProtocolVersion6(InternetProtocolVersion6Subnet),
}

impl InternetSubnet {
  pub const fn new(
    addr: InternetAddress,
    prefix_len: u8,
  ) -> core::result::Result<InternetSubnet, console_core_never::Never> {
    Ok(match addr {
      InternetAddress::InternetProtocolVersion4(addr_2) => {
        let Ok(internet_protocol_version4subnet) =
          InternetProtocolVersion4Subnet::new(addr_2, prefix_len);

        InternetSubnet::InternetProtocolVersion4(internet_protocol_version4subnet)
      }
      InternetAddress::InternetProtocolVersion6(addr_3) => {
        let Ok(internet_protocol_version6subnet) =
          InternetProtocolVersion6Subnet::new(addr_3, prefix_len);

        InternetSubnet::InternetProtocolVersion6(internet_protocol_version6subnet)
      }
    })
  }

  pub const fn address(
    &self,
  ) -> core::result::Result<InternetAddress, console_core_never::Never> {
    Ok(match *self {
      InternetSubnet::InternetProtocolVersion4(cidr) => {
        let Ok(address) = cidr.address();

        InternetAddress::InternetProtocolVersion4(address)
      }
      InternetSubnet::InternetProtocolVersion6(cidr) => {
        let Ok(address) = cidr.address();

        InternetAddress::InternetProtocolVersion6(address)
      }
    })
  }

  pub const fn prefix_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    Ok(match *self {
      InternetSubnet::InternetProtocolVersion4(cidr) => {
        let Ok(prefix_len) = cidr.prefix_len();

        prefix_len
      }
      InternetSubnet::InternetProtocolVersion6(cidr) => {
        let Ok(prefix_len) = cidr.prefix_len();

        prefix_len
      }
    })
  }

  pub fn contains_addr(
    &self,
    addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    Ok(crate::explicit_answers::Membership::from({
      match (self, addr) {
        (
          InternetSubnet::InternetProtocolVersion4(cidr),
          InternetAddress::InternetProtocolVersion4(addr_2),
        ) => {
          let Ok(contains_addr) = cidr.contains_addr(addr_2);

          matches!(
            contains_addr,
            crate::explicit_answers::Membership::Contained
          )
        }
        (
          InternetSubnet::InternetProtocolVersion6(cidr),
          InternetAddress::InternetProtocolVersion6(addr_3),
        ) => {
          let Ok(contains_addr) = cidr.contains_addr(addr_3);

          matches!(
            contains_addr,
            crate::explicit_answers::Membership::Contained
          )
        }
        _ => false,
      }
    }))
  }

  pub fn contains_subnet(
    &self,
    subnet: &InternetSubnet,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    Ok(crate::explicit_answers::Membership::from({
      match (self, subnet) {
        (
          InternetSubnet::InternetProtocolVersion4(cidr),
          InternetSubnet::InternetProtocolVersion4(other),
        ) => {
          let Ok(contains_subnet) = cidr.contains_subnet(other);

          matches!(
            contains_subnet,
            crate::explicit_answers::Membership::Contained
          )
        }
        (
          InternetSubnet::InternetProtocolVersion6(cidr),
          InternetSubnet::InternetProtocolVersion6(other),
        ) => {
          let Ok(contains_subnet) = cidr.contains_subnet(other);

          matches!(
            contains_subnet,
            crate::explicit_answers::Membership::Contained
          )
        }
        _ => false,
      }
    }))
  }
}

impl From<InternetProtocolVersion4Subnet> for InternetSubnet {
  fn from(addr: InternetProtocolVersion4Subnet) -> Self {
    InternetSubnet::InternetProtocolVersion4(addr)
  }
}

impl From<InternetProtocolVersion6Subnet> for InternetSubnet {
  fn from(addr: InternetProtocolVersion6Subnet) -> Self {
    InternetSubnet::InternetProtocolVersion6(addr)
  }
}

impl fmt::Display for InternetSubnet {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetSubnet::InternetProtocolVersion4(cidr) => write!(f, "{cidr}"),
      InternetSubnet::InternetProtocolVersion6(cidr) => write!(f, "{cidr}"),
    }
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  allow(
    explicit065_checked_constructors,
    reason = "Every address and port pair is representable on the wire. Parsing validates the textual spelling and the socket checks whether it can connect."
  )
)]
pub struct InternetEndpoint {
  pub addr: InternetAddress,
  pub port: u16,
}

impl InternetEndpoint {
  pub const fn new(
    addr: InternetAddress,
    port: u16,
  ) -> core::result::Result<InternetEndpoint, console_core_never::Never> {
    Ok(InternetEndpoint { addr, port })
  }
}

impl From<::core::net::SocketAddr> for InternetEndpoint {
  fn from(x: ::core::net::SocketAddr) -> InternetEndpoint {
    InternetEndpoint {
      addr: Into::<crate::wire::InternetAddress>::into(x.ip()),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV4> for InternetEndpoint {
  fn from(x: ::core::net::SocketAddrV4) -> InternetEndpoint {
    InternetEndpoint {
      addr: Into::<crate::wire::InternetAddress>::into(*x.ip()),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV6> for InternetEndpoint {
  fn from(x: ::core::net::SocketAddrV6) -> InternetEndpoint {
    InternetEndpoint {
      addr: Into::<crate::wire::InternetAddress>::into(*x.ip()),
      port: x.port(),
    }
  }
}

impl From<InternetEndpoint> for ::core::net::SocketAddr {
  fn from(x: InternetEndpoint) -> ::core::net::SocketAddr {
    ::core::net::SocketAddr::new(Into::<core::net::IpAddr>::into(x.addr), x.port)
  }
}

impl fmt::Display for InternetEndpoint {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    fmt::Display::fmt(&core::net::SocketAddr::from(*self), f)
  }
}

impl<T: Into<InternetAddress>> From<(T, u16)> for InternetEndpoint {
  fn from((addr, port): (T, u16)) -> InternetEndpoint {
    InternetEndpoint {
      addr: Into::<crate::wire::InternetAddress>::into(addr),
      port,
    }
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Default)]
pub struct InternetListenEndpoint {
  pub addr: Option<InternetAddress>,
  pub port: u16,
}

impl InternetListenEndpoint {
  pub fn is_specified(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Specification, console_core_never::Never> {
    Ok(crate::explicit_answers::Specification::from(!matches!(
      (&self.addr, self.port),
      (Some(_), 1..)
    )))
  }
}

impl From<::core::net::SocketAddr> for InternetListenEndpoint {
  fn from(x: ::core::net::SocketAddr) -> InternetListenEndpoint {
    InternetListenEndpoint {
      addr: Some(Into::<crate::wire::InternetAddress>::into(x.ip())),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV4> for InternetListenEndpoint {
  fn from(x: ::core::net::SocketAddrV4) -> InternetListenEndpoint {
    InternetListenEndpoint {
      addr: Some(Into::<crate::wire::InternetAddress>::into(*x.ip())),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV6> for InternetListenEndpoint {
  fn from(x: ::core::net::SocketAddrV6) -> InternetListenEndpoint {
    InternetListenEndpoint {
      addr: Some(Into::<crate::wire::InternetAddress>::into(*x.ip())),
      port: x.port(),
    }
  }
}

impl fmt::Display for InternetListenEndpoint {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self.addr {
      Some(addr) => fmt::Display::fmt(
        &InternetEndpoint {
          addr,
          port: self.port,
        },
        f,
      ),
      None => {
        write!(f, "*:{}", self.port)
      }
    }
  }
}

impl From<u16> for InternetListenEndpoint {
  fn from(port: u16) -> InternetListenEndpoint {
    InternetListenEndpoint { addr: None, port }
  }
}

impl From<InternetEndpoint> for InternetListenEndpoint {
  fn from(endpoint: InternetEndpoint) -> InternetListenEndpoint {
    InternetListenEndpoint {
      addr: Some(endpoint.addr),
      port: endpoint.port,
    }
  }
}

impl<T: Into<InternetAddress>> From<(T, u16)> for InternetListenEndpoint {
  fn from((addr, port): (T, u16)) -> InternetListenEndpoint {
    InternetListenEndpoint {
      addr: Some(Into::<crate::wire::InternetAddress>::into(addr)),
      port,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InternetRepresentation {
  InternetProtocolVersion4(InternetProtocolVersion4Representation),
  InternetProtocolVersion6(InternetProtocolVersion6Representation),
}

impl From<InternetProtocolVersion4Representation> for InternetRepresentation {
  fn from(repr: InternetProtocolVersion4Representation) -> InternetRepresentation {
    InternetRepresentation::InternetProtocolVersion4(repr)
  }
}

impl From<InternetProtocolVersion6Representation> for InternetRepresentation {
  fn from(repr: InternetProtocolVersion6Representation) -> InternetRepresentation {
    InternetRepresentation::InternetProtocolVersion6(repr)
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const VER: Field = 0..1;
}

impl<T: AsRef<[u8]>> Packet<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<Packet<T>, console_core_never::Never> {
    Ok(Packet { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<Packet<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  pub fn check_len(&self) -> Result<()> {
    match crate::explicit_answers::Flag::from(
      {
        let Ok(length) =
          console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
        length
      } < field::VER.end,
    ) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  pub fn version(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::VER.start);
        byte
      },
      4_u32,
    ))
  }
}

impl InternetRepresentation {
  pub fn new(
    src_addr: InternetAddress,
    dst_addr: InternetAddress,
    next_header: InternetProtocol,
    payload_len: u32,
    hop_limit: u8,
  ) -> Result<Self> {
    Ok(match (src_addr, dst_addr) {
      (
        InternetAddress::InternetProtocolVersion4(src_addr_2),
        InternetAddress::InternetProtocolVersion4(dst_addr_2),
      ) => Self::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        src_addr: src_addr_2,
        dst_addr: dst_addr_2,
        next_header,
        payload_len,
        hop_limit,
      }),
      (
        InternetAddress::InternetProtocolVersion6(src_addr_3),
        InternetAddress::InternetProtocolVersion6(dst_addr_3),
      ) => Self::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        src_addr: src_addr_3,
        dst_addr: dst_addr_3,
        next_header,
        payload_len,
        hop_limit,
      }),
      (
        InternetAddress::InternetProtocolVersion4(_),
        InternetAddress::InternetProtocolVersion6(_),
      )
      | (
        InternetAddress::InternetProtocolVersion6(_),
        InternetAddress::InternetProtocolVersion4(_),
      ) => return Err(Error),
    })
  }

  pub fn parse<T: AsRef<[u8]> + ?Sized>(
    packet: &Packet<&T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<InternetRepresentation> {
    packet.check_len()?;

    let Ok(version) = packet.version();

    match version {
      4 => Self::parse_for_new_checked(packet, checksum_caps),
      6 => Self::parse_new_checked(packet),
      _ => Err(Error),
    }
  }

  fn parse_for_new_checked<T: AsRef<[u8]> + ?Sized>(
    packet: &Packet<&T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<InternetRepresentation> {
    let packet_2 = InternetProtocolVersion4Packet::new_checked(packet.buffer)?;
    let ipv4_repr = InternetProtocolVersion4Representation::parse(&packet_2, checksum_caps)?;
    Ok(InternetRepresentation::InternetProtocolVersion4(ipv4_repr))
  }

  fn parse_new_checked<T: AsRef<[u8]> + ?Sized>(
    packet: &Packet<&T>,
  ) -> Result<InternetRepresentation> {
    let packet_3 = InternetProtocolVersion6Packet::new_checked(packet.buffer)?;
    let ipv6_repr = InternetProtocolVersion6Representation::parse(&packet_3)?;
    Ok(InternetRepresentation::InternetProtocolVersion6(ipv6_repr))
  }

  pub const fn version(
    &self,
  ) -> core::result::Result<InternetVersion, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(_) => {
        InternetVersion::InternetProtocolVersion4
      }
      InternetRepresentation::InternetProtocolVersion6(_) => {
        InternetVersion::InternetProtocolVersion6
      }
    })
  }

  pub const fn src_addr(
    &self,
  ) -> core::result::Result<InternetAddress, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => {
        InternetAddress::InternetProtocolVersion4(repr.src_addr)
      }
      InternetRepresentation::InternetProtocolVersion6(repr) => {
        InternetAddress::InternetProtocolVersion6(repr.src_addr)
      }
    })
  }

  pub const fn dst_addr(
    &self,
  ) -> core::result::Result<InternetAddress, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => {
        InternetAddress::InternetProtocolVersion4(repr.dst_addr)
      }
      InternetRepresentation::InternetProtocolVersion6(repr) => {
        InternetAddress::InternetProtocolVersion6(repr.dst_addr)
      }
    })
  }

  pub const fn next_header(
    &self,
  ) -> core::result::Result<InternetProtocol, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => repr.next_header,
      InternetRepresentation::InternetProtocolVersion6(repr) => repr.next_header,
    })
  }

  pub const fn payload_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => repr.payload_len,
      InternetRepresentation::InternetProtocolVersion6(repr) => repr.payload_len,
    })
  }

  pub fn set_payload_len(
    &mut self,
    length: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    match self {
      InternetRepresentation::InternetProtocolVersion4(
        InternetProtocolVersion4Representation { payload_len, .. },
      ) => *payload_len = length,
      InternetRepresentation::InternetProtocolVersion6(
        InternetProtocolVersion6Representation { payload_len, .. },
      ) => *payload_len = length,
    };

    Ok(())
  }

  pub const fn hop_limit(&self) -> core::result::Result<u8, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(
        InternetProtocolVersion4Representation { hop_limit, .. },
      ) => hop_limit,
      InternetRepresentation::InternetProtocolVersion6(
        InternetProtocolVersion6Representation { hop_limit, .. },
      ) => hop_limit,
    })
  }

  pub fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => {
        let Ok(buffer_len) = repr.buffer_len();

        buffer_len
      }
      InternetRepresentation::InternetProtocolVersion6(repr) => {
        let Ok(buffer_len) = repr.buffer_len();

        buffer_len
      }
    })
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    buffer: T,
    _checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      InternetRepresentation::InternetProtocolVersion4(repr) => {
        let Ok(mut internet_protocol_version4packet) =
          InternetProtocolVersion4Packet::new_unchecked(buffer);
        let Ok(emit) = repr.emit(&mut internet_protocol_version4packet, _checksum_caps);

        emit
      }
      InternetRepresentation::InternetProtocolVersion6(repr) => {
        let Ok(mut internet_protocol_version6packet) =
          InternetProtocolVersion6Packet::new_unchecked(buffer);
        let Ok(emit) = repr.emit(&mut internet_protocol_version6packet);

        emit
      }
    };

    Ok(())
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let Ok(payload_len) = self.payload_len();

    Ok(u32::wrapping_add(header_len, payload_len))
  }
}

pub mod checksum {

  use super::*;

  fn propagate_carries(word: u32) -> core::result::Result<u16, console_core_never::Never> {
    let sum = u32::wrapping_shr(word, 16_u32).wrapping_add(word & 0xffff);
    console_core_number_conversion::wrapped(
      u32::wrapping_shr(sum, 16_u32).wrapping_add(sum & 0xffff),
    )
  }

  pub fn data(data: &[u8]) -> core::result::Result<u16, console_core_never::Never> {
    let (words, tail) = data.as_chunks::<2>();
    let sum = words.iter().fold(0_u32, |acc, word| {
      acc.wrapping_add(u32::from(u16::from_be_bytes(*word)))
    });
    let last = match tail.first() {
      Some(&byte) => u32::from(u16::from_be_bytes([byte, 0])),
      None => 0,
    };
    propagate_carries(sum.wrapping_add(last))
  }

  pub fn combine(checksums: &[u16]) -> core::result::Result<u16, console_core_never::Never> {
    let mut accum: u32 = 0;

    for &word in checksums {
      accum = u32::wrapping_add(accum, u32::from(word));
    }

    propagate_carries(accum)
  }

  pub fn pseudo_header_v4(
    src_addr: &InternetProtocolVersion4Address,
    dst_addr: &InternetProtocolVersion4Address,
    next_header: InternetProtocol,
    length: u32,
  ) -> core::result::Result<u16, console_core_never::Never> {
    let Ok(src) = data(&src_addr.octets());
    let Ok(dst) = data(&dst_addr.octets());
    let Ok(payload) = data(&length.to_be_bytes());
    combine(&[src, dst, u16::from(u8::from(next_header)), payload])
  }

  pub fn pseudo_header_v6(
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    next_header: InternetProtocol,
    length: u32,
  ) -> core::result::Result<u16, console_core_never::Never> {
    let Ok(src) = data(&src_addr.octets());
    let Ok(dst) = data(&dst_addr.octets());
    let Ok(payload) = data(&length.to_be_bytes());
    combine(&[src, dst, u16::from(u8::from(next_header)), payload])
  }

  pub fn pseudo_header(
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    next_header: InternetProtocol,
    length: u32,
  ) -> crate::wire::Result<u16> {
    Ok(match (src_addr, dst_addr) {
      (
        InternetAddress::InternetProtocolVersion4(src_addr_2),
        InternetAddress::InternetProtocolVersion4(dst_addr_2),
      ) => {
        let Ok(explicit_value) = pseudo_header_v4(src_addr_2, dst_addr_2, next_header, length);
        explicit_value
      }
      (
        InternetAddress::InternetProtocolVersion6(src_addr_3),
        InternetAddress::InternetProtocolVersion6(dst_addr_3),
      ) => {
        let Ok(explicit_value) = pseudo_header_v6(src_addr_3, dst_addr_3, next_header, length);
        explicit_value
      }
      (
        InternetAddress::InternetProtocolVersion4(_),
        InternetAddress::InternetProtocolVersion6(_),
      )
      | (
        InternetAddress::InternetProtocolVersion6(_),
        InternetAddress::InternetProtocolVersion4(_),
      ) => return Err(crate::wire::Error),
    })
  }

  pub(crate) fn format_checksum(
    f: &mut fmt::Formatter,
    correct: crate::explicit_answers::ChecksumValidity,
    partially_correct: crate::explicit_answers::ChecksumValidity,
  ) -> fmt::Result {
    match correct {
      crate::explicit_answers::ChecksumValidity::Invalid => match partially_correct {
        crate::explicit_answers::ChecksumValidity::Valid => {
          write!(f, " (partial checksum correct)")
        }
        crate::explicit_answers::ChecksumValidity::Invalid => {
          write!(f, " (checksum incorrect)")
        }
      },
      crate::explicit_answers::ChecksumValidity::Valid => Ok(()),
    }
  }
}

use crate::wire::pretty_print::PrettyIndent;

pub fn pretty_print_ip_payload<T: Into<InternetRepresentation>>(
  f: &mut fmt::Formatter,
  indent: &mut PrettyIndent,
  ip_repr: T,
  payload: &[u8],
) -> fmt::Result {
  use super::pretty_print::PrettyPrint;
  use crate::wire::InternetControlMessageProtocolVersion4Packet;
  use crate::wire::internet_protocol::checksum::format_checksum;
  use crate::wire::{
    TransmissionControlProtocolPacket, TransmissionControlProtocolRepresentation,
    UserDatagramProtocolPacket, UserDatagramProtocolRepresentation,
  };

  let Ok(checksum_caps) = ChecksumCapabilities::ignored();
  let repr = Into::<crate::wire::InternetRepresentation>::into(ip_repr);

  let Ok(header) = repr.next_header();

  match header {
    InternetProtocol::InternetControlMessageProtocol => {
      indent.increase(f)?;
      InternetControlMessageProtocolVersion4Packet::<&[u8]>::pretty_print(&payload, f, indent)
    }
    InternetProtocol::UserDatagramProtocol => {
      indent.increase(f)?;

      let datagram = match UserDatagramProtocolPacket::<&[u8]>::new_checked(payload) {
        Err(err) => return write!(f, "{indent}({err})"),
        Ok(packet) => packet,
      };
      let Ok(src_addr) = repr.src_addr();
      let Ok(dst_addr) = repr.dst_addr();
      let udp_header = match UserDatagramProtocolRepresentation::parse(
        &datagram,
        &src_addr,
        &dst_addr,
        &checksum_caps,
      ) {
        Err(err) => return write!(f, "{indent}{datagram} ({err})"),
        Ok(parsed) => parsed,
      };
      let Ok(data) = datagram.payload();
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      write!(f, "{indent}{udp_header} len={length}")?;
      let Ok(full) = datagram.verify_checksum(&src_addr, &dst_addr);
      let Ok(partial) = datagram.verify_partial_checksum(&src_addr, &dst_addr);

      format_checksum(f, full, partial)
    }
    InternetProtocol::TransmissionControlProtocol => {
      indent.increase(f)?;

      let segment = match TransmissionControlProtocolPacket::<&[u8]>::new_checked(payload) {
        Err(err) => return write!(f, "{indent}({err})"),
        Ok(packet) => packet,
      };
      let Ok(src_addr) = repr.src_addr();
      let Ok(dst_addr) = repr.dst_addr();
      let tcp_header = match TransmissionControlProtocolRepresentation::parse(
        &segment,
        &src_addr,
        &dst_addr,
        &checksum_caps,
      ) {
        Err(err) => return write!(f, "{indent}{segment} ({err})"),
        Ok(parsed) => parsed,
      };
      write!(f, "{indent}{tcp_header}")?;
      let Ok(full) = segment.verify_checksum(&src_addr, &dst_addr);
      let Ok(partial) = segment.verify_partial_checksum(&src_addr, &dst_addr);

      format_checksum(f, full, partial)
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
    | InternetProtocol::Unknown(_) => Ok(()),
  }
}

#[cfg(test)]
pub(crate) mod test {
  use super::*;
  use crate::wire::{InternetAddress, InternetRepresentation};
  use crate::wire::{InternetProtocolVersion4Address, InternetProtocolVersion4Representation};

  #[test]
  fn to_prefix_len_ipv4() {
    fn test_eq<A: Into<InternetAddress>>(
      prefix_len: u8,
      mask: A,
    ) -> core::result::Result<(), console_core_never::Never> {
      {
        assert_eq!(Some(prefix_len), {
          let Ok(explicit_value) = Into::<crate::wire::InternetAddress>::into(mask).prefix_len();
          explicit_value
        });
      };

      Ok(())
    }

    let Ok(()) = test_eq(0, InternetProtocolVersion4Address::new(0, 0, 0, 0));
    let Ok(()) = test_eq(1, InternetProtocolVersion4Address::new(128, 0, 0, 0));
    let Ok(()) = test_eq(2, InternetProtocolVersion4Address::new(192, 0, 0, 0));
    let Ok(()) = test_eq(3, InternetProtocolVersion4Address::new(224, 0, 0, 0));
    let Ok(()) = test_eq(4, InternetProtocolVersion4Address::new(240, 0, 0, 0));
    let Ok(()) = test_eq(5, InternetProtocolVersion4Address::new(248, 0, 0, 0));
    let Ok(()) = test_eq(6, InternetProtocolVersion4Address::new(252, 0, 0, 0));
    let Ok(()) = test_eq(7, InternetProtocolVersion4Address::new(254, 0, 0, 0));
    let Ok(()) = test_eq(8, InternetProtocolVersion4Address::new(255, 0, 0, 0));
    let Ok(()) = test_eq(9, InternetProtocolVersion4Address::new(255, 128, 0, 0));
    let Ok(()) = test_eq(10, InternetProtocolVersion4Address::new(255, 192, 0, 0));
    let Ok(()) = test_eq(11, InternetProtocolVersion4Address::new(255, 224, 0, 0));
    let Ok(()) = test_eq(12, InternetProtocolVersion4Address::new(255, 240, 0, 0));
    let Ok(()) = test_eq(13, InternetProtocolVersion4Address::new(255, 248, 0, 0));
    let Ok(()) = test_eq(14, InternetProtocolVersion4Address::new(255, 252, 0, 0));
    let Ok(()) = test_eq(15, InternetProtocolVersion4Address::new(255, 254, 0, 0));
    let Ok(()) = test_eq(16, InternetProtocolVersion4Address::new(255, 255, 0, 0));
    let Ok(()) = test_eq(17, InternetProtocolVersion4Address::new(255, 255, 128, 0));
    let Ok(()) = test_eq(18, InternetProtocolVersion4Address::new(255, 255, 192, 0));
    let Ok(()) = test_eq(19, InternetProtocolVersion4Address::new(255, 255, 224, 0));
    let Ok(()) = test_eq(20, InternetProtocolVersion4Address::new(255, 255, 240, 0));
    let Ok(()) = test_eq(21, InternetProtocolVersion4Address::new(255, 255, 248, 0));
    let Ok(()) = test_eq(22, InternetProtocolVersion4Address::new(255, 255, 252, 0));
    let Ok(()) = test_eq(23, InternetProtocolVersion4Address::new(255, 255, 254, 0));
    let Ok(()) = test_eq(24, InternetProtocolVersion4Address::new(255, 255, 255, 0));
    let Ok(()) = test_eq(25, InternetProtocolVersion4Address::new(255, 255, 255, 128));
    let Ok(()) = test_eq(26, InternetProtocolVersion4Address::new(255, 255, 255, 192));
    let Ok(()) = test_eq(27, InternetProtocolVersion4Address::new(255, 255, 255, 224));
    let Ok(()) = test_eq(28, InternetProtocolVersion4Address::new(255, 255, 255, 240));
    let Ok(()) = test_eq(29, InternetProtocolVersion4Address::new(255, 255, 255, 248));
    let Ok(()) = test_eq(30, InternetProtocolVersion4Address::new(255, 255, 255, 252));
    let Ok(()) = test_eq(31, InternetProtocolVersion4Address::new(255, 255, 255, 254));
    let Ok(()) = test_eq(32, InternetProtocolVersion4Address::new(255, 255, 255, 255));
  }

  #[test]
  fn to_prefix_len_ipv4_error() {
    let Ok(prefix_len) =
      InternetAddress::from(InternetProtocolVersion4Address::new(255, 255, 255, 1)).prefix_len();
    assert_eq!(None, prefix_len);
  }

  #[test]
  fn to_prefix_len_ipv6() {
    fn test_eq<A: Into<InternetAddress>>(
      prefix_len: u8,
      mask: A,
    ) -> core::result::Result<(), console_core_never::Never> {
      {
        assert_eq!(Some(prefix_len), {
          let Ok(explicit_value) = Into::<crate::wire::InternetAddress>::into(mask).prefix_len();
          explicit_value
        });
      };

      Ok(())
    }

    let Ok(()) = test_eq(
      0,
      InternetProtocolVersion6Address::new(0, 0, 0, 0, 0, 0, 0, 0),
    );
    let Ok(()) = test_eq(
      128,
      InternetProtocolVersion6Address::new(
        0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
      ),
    );
  }

  #[test]
  fn to_prefix_len_ipv6_error() {
    let Ok(prefix_len) = InternetAddress::from(InternetProtocolVersion6Address::new(
      0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0, 1,
    ))
    .prefix_len();
    assert_eq!(None, prefix_len);
  }

  #[test]
  fn parse_ipv4_packet() -> ::core::result::Result<(), crate::wire::Error> {
    let ipv4_packet_bytes: [u8; 20] = [
      0x45, 0x00, 0x00, 0x14, 0x00, 0x01, 0x40, 0x00, 0x40, 0x01, 0xd2, 0x7c, 0x11, 0x12, 0x13,
      0x14, 0x21, 0x22, 0x23, 0x24,
    ];

    let expected = InternetProtocolVersion4Representation {
      src_addr: crate::wire::internet_protocol_version_4::InternetProtocolVersion4Address::new(
        0x11, 0x12, 0x13, 0x14,
      ),
      dst_addr: crate::wire::internet_protocol_version_4::InternetProtocolVersion4Address::new(
        0x21, 0x22, 0x23, 0x24,
      ),
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len: 0,
      hop_limit: 64,
    };

    let Ok(packet) = Packet::new_unchecked(ipv4_packet_bytes.as_slice());
    let ip_repr = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default())?;
    let Ok(version) = ip_repr.version();
    assert_eq!(version, InternetVersion::InternetProtocolVersion4);

    assert_eq!(
      ip_repr,
      InternetRepresentation::InternetProtocolVersion4(expected)
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(inner, ipv4_packet_bytes);
    Ok(())
  }

  #[test]
  fn parse_ipv4_packet_error() {
    let ipv4_packet_bytes: [u8; 29] = [
      0x45, 0x00, 0x00, 0x1e, 0x01, 0x02, 0x62, 0x03, 0x1a, 0x01, 0xd5, 0x6e, 0x11, 0x12, 0x13,
      0x14, 0x21, 0x22, 0x23, 0x24, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    let Ok(packet) = Packet::new_unchecked(ipv4_packet_bytes.as_slice());
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(matches!(ip_repr_result, Err(crate::wire::Error)));
  }

  #[test]
  fn parse_ipv6_packet() -> ::core::result::Result<(), crate::wire::Error> {
    let ipv6_packet_bytes: [u8; 52] = [
      0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
      0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff, 0xff,
    ];

    let expected = InternetProtocolVersion6Representation {
      src_addr: crate::wire::internet_protocol_version_6::InternetProtocolVersion6Address::new(
        0xfe80, 0, 0, 0, 0, 0, 0, 1,
      ),
      dst_addr: crate::wire::internet_protocol_version_6::InternetProtocolVersion6Address::new(
        0xff02, 0, 0, 0, 0, 0, 0, 1,
      ),
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: 12,
      hop_limit: 64,
    };

    let Ok(packet) = Packet::new_unchecked(ipv6_packet_bytes.as_slice());
    let ip_repr = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default())?;
    let Ok(version) = ip_repr.version();
    assert_eq!(version, InternetVersion::InternetProtocolVersion6);

    assert_eq!(
      ip_repr,
      InternetRepresentation::InternetProtocolVersion6(expected)
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(inner, ipv6_packet_bytes);
    Ok(())
  }

  #[test]
  fn parse_ipv6_packet_error() {
    let ipv6_packet_bytes: [u8; 51] = [
      0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
      0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff,
    ];

    let Ok(packet) = Packet::new_unchecked(ipv6_packet_bytes.as_slice());
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(matches!(ip_repr_result, Err(crate::wire::Error)));
  }

  #[test]
  fn parse_packet_too_short() {
    let ip_packet = [0u8; 0];
    let packet_result = Packet::new_checked(ip_packet.as_slice());
    assert!(matches!(packet_result, Err(crate::wire::Error)));
  }

  #[test]
  fn parse_packet_invalid_version() {
    let packet_bytes: [u8; 1] = [0xFF];
    let Ok(packet) = Packet::new_unchecked(packet_bytes.as_slice());
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(matches!(ip_repr_result, Err(crate::wire::Error)));
  }
}
