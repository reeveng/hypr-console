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

/// Internet protocol version.
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum Version {
  InternetProtocolVersion4,
  InternetProtocolVersion6,
}

impl Version {
  /// Return the version of an IP packet stored in the provided buffer.
  ///
  /// This function never returns `Ok(InternetVersion::Unspecified)`; instead,
  /// unknown versions result in `Err(Error)`.
  pub const fn of_packet(data: &[u8]) -> Result<Version> {
    match data[0] >> 4 {
      4 => Ok(Version::InternetProtocolVersion4),
      6 => Ok(Version::InternetProtocolVersion6),
      _ => Err(Error),
    }
  }
}

impl fmt::Display for Version {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Version::InternetProtocolVersion4 => write!(f, "IPv4"),
      Version::InternetProtocolVersion6 => write!(f, "IPv6"),
    }
  }
}

enum_with_unknown! {
    /// IP datagram encapsulated protocol.
    pub enum Protocol(u8) {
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

impl fmt::Display for Protocol {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Protocol::HopByHop => write!(f, "Hop-by-Hop"),
      Protocol::InternetControlMessageProtocol => write!(f, "ICMP"),
      Protocol::InternetGroupManagementProtocol => write!(f, "IGMP"),
      Protocol::TransmissionControlProtocol => write!(f, "TCP"),
      Protocol::UserDatagramProtocol => write!(f, "UDP"),
      Protocol::InternetProtocolVersion6Route => write!(f, "IPv6-Route"),
      Protocol::InternetProtocolVersion6Frag => write!(f, "IPv6-Frag"),
      Protocol::InternetSecEsp => write!(f, "IPsec-ESP"),
      Protocol::InternetSecAh => write!(f, "IPsec-AH"),
      Protocol::InternetControlMessageProtocolVersion6 => write!(f, "ICMPv6"),
      Protocol::InternetProtocolVersion6NoNxt => write!(f, "IPv6-NoNxt"),
      Protocol::InternetProtocolVersion6Opts => write!(f, "IPv6-Opts"),
      Protocol::Unknown(id) => write!(f, "0x{id:02x}"),
    }
  }
}

/// An internetworking address.
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum Address {
  /// An IPv4 address.
  InternetProtocolVersion4(InternetProtocolVersion4Address),
  /// An IPv6 address.
  InternetProtocolVersion6(InternetProtocolVersion6Address),
}

impl Address {
  /// Create an address wrapping an IPv4 address with the given octets.
  #[must_use]
  pub const fn v4(a0: u8, a1: u8, a2: u8, a3: u8) -> Address {
    Address::InternetProtocolVersion4(InternetProtocolVersion4Address::new(a0, a1, a2, a3))
  }

  /// Create an address wrapping an IPv6 address with the given octets.
  #[allow(clippy::too_many_arguments)]
  #[must_use]
  pub const fn v6(
    a0: u16,
    a1: u16,
    a2: u16,
    a3: u16,
    a4: u16,
    a5: u16,
    a6: u16,
    a7: u16,
  ) -> Address {
    Address::InternetProtocolVersion6(InternetProtocolVersion6Address::new(
      a0, a1, a2, a3, a4, a5, a6, a7,
    ))
  }

  /// Return the protocol version.
  #[must_use]
  pub const fn version(&self) -> Version {
    match self {
      Address::InternetProtocolVersion4(_) => Version::InternetProtocolVersion4,
      Address::InternetProtocolVersion6(_) => Version::InternetProtocolVersion6,
    }
  }

  /// Query whether the address is a valid unicast address.
  #[must_use]
  pub fn is_unicast(&self) -> bool {
    match self {
      Address::InternetProtocolVersion4(addr) => addr.x_is_unicast(),
      Address::InternetProtocolVersion6(addr) => addr.x_is_unicast(),
    }
  }

  /// Query whether the address is a valid multicast address.
  #[must_use]
  pub const fn is_multicast(&self) -> bool {
    match self {
      Address::InternetProtocolVersion4(addr) => addr.is_multicast(),
      Address::InternetProtocolVersion6(addr) => addr.is_multicast(),
    }
  }

  /// Query whether the address is the broadcast address.
  #[must_use]
  pub fn is_broadcast(&self) -> bool {
    match self {
      Address::InternetProtocolVersion4(addr) => addr.is_broadcast(),
      Address::InternetProtocolVersion6(_) => false,
    }
  }

  /// Query whether the address falls into the "unspecified" range.
  #[must_use]
  pub fn is_unspecified(&self) -> bool {
    match self {
      Address::InternetProtocolVersion4(addr) => addr.is_unspecified(),
      Address::InternetProtocolVersion6(addr) => addr.is_unspecified(),
    }
  }

  /// If `self` is a CIDR-compatible subnet mask, return `Some(prefix_len)`,
  /// where `prefix_len` is the number of leading zeroes. Return `None` otherwise.
  #[must_use]
  pub fn prefix_len(&self) -> Option<u8> {
    match self {
      Address::InternetProtocolVersion4(addr) => addr.prefix_len(),
      Address::InternetProtocolVersion6(addr) => addr.prefix_len(),
    }
  }
}

impl From<::core::net::IpAddr> for Address {
  fn from(x: ::core::net::IpAddr) -> Address {
    match x {
      ::core::net::IpAddr::V4(internet_protocol_version_4) => {
        Address::InternetProtocolVersion4(internet_protocol_version_4)
      }
      ::core::net::IpAddr::V6(internet_protocol_version_6) => {
        Address::InternetProtocolVersion6(internet_protocol_version_6)
      }
    }
  }
}

impl From<Address> for ::core::net::IpAddr {
  fn from(x: Address) -> ::core::net::IpAddr {
    match x {
      Address::InternetProtocolVersion4(internet_protocol_version_4) => {
        ::core::net::IpAddr::V4(internet_protocol_version_4)
      }
      Address::InternetProtocolVersion6(internet_protocol_version_6) => {
        ::core::net::IpAddr::V6(internet_protocol_version_6)
      }
    }
  }
}

impl From<InternetProtocolVersion4Address> for Address {
  fn from(internet_protocol_version_4: InternetProtocolVersion4Address) -> Address {
    Address::InternetProtocolVersion4(internet_protocol_version_4)
  }
}

impl From<InternetProtocolVersion6Address> for Address {
  fn from(addr: InternetProtocolVersion6Address) -> Self {
    Address::InternetProtocolVersion6(addr)
  }
}

impl fmt::Display for Address {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Address::InternetProtocolVersion4(addr) => write!(f, "{addr}"),
      Address::InternetProtocolVersion6(addr) => write!(f, "{addr}"),
    }
  }
}

/// A specification of a CIDR block, containing an address and a variable-length
/// subnet masking prefix length.
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum Cidr {
  InternetProtocolVersion4(InternetProtocolVersion4Subnet),
  InternetProtocolVersion6(InternetProtocolVersion6Subnet),
}

impl Cidr {
  /// Create a CIDR block from the given address and prefix length.
  ///
  /// # Panics
  /// This function panics if the given prefix length is invalid for the given address.
  #[must_use]
  pub const fn new(addr: Address, prefix_len: u8) -> Cidr {
    match addr {
      Address::InternetProtocolVersion4(addr_2) => {
        Cidr::InternetProtocolVersion4(InternetProtocolVersion4Subnet::new(addr_2, prefix_len))
      }
      Address::InternetProtocolVersion6(addr_3) => {
        Cidr::InternetProtocolVersion6(InternetProtocolVersion6Subnet::new(addr_3, prefix_len))
      }
    }
  }

  /// Return the IP address of this CIDR block.
  #[must_use]
  pub const fn address(&self) -> Address {
    match *self {
      Cidr::InternetProtocolVersion4(cidr) => Address::InternetProtocolVersion4(cidr.address()),
      Cidr::InternetProtocolVersion6(cidr) => Address::InternetProtocolVersion6(cidr.address()),
    }
  }

  /// Return the prefix length of this CIDR block.
  #[must_use]
  pub const fn prefix_len(&self) -> u8 {
    match *self {
      Cidr::InternetProtocolVersion4(cidr) => cidr.prefix_len(),
      Cidr::InternetProtocolVersion6(cidr) => cidr.prefix_len(),
    }
  }

  /// Query whether the subnetwork described by this CIDR block contains
  /// the given address.
  #[must_use]
  pub fn contains_addr(&self, addr: &Address) -> bool {
    match (self, addr) {
      (Cidr::InternetProtocolVersion4(cidr), Address::InternetProtocolVersion4(addr_2)) => {
        cidr.contains_addr(addr_2)
      }
      (Cidr::InternetProtocolVersion6(cidr), Address::InternetProtocolVersion6(addr_3)) => {
        cidr.contains_addr(addr_3)
      }
      #[allow(unreachable_patterns)]
      _ => false,
    }
  }

  /// Query whether the subnetwork described by this CIDR block contains
  /// the subnetwork described by the given CIDR block.
  #[must_use]
  pub fn contains_subnet(&self, subnet: &Cidr) -> bool {
    match (self, subnet) {
      (Cidr::InternetProtocolVersion4(cidr), Cidr::InternetProtocolVersion4(other)) => {
        cidr.contains_subnet(other)
      }
      (Cidr::InternetProtocolVersion6(cidr), Cidr::InternetProtocolVersion6(other)) => {
        cidr.contains_subnet(other)
      }
      #[allow(unreachable_patterns)]
      _ => false,
    }
  }
}

impl From<InternetProtocolVersion4Subnet> for Cidr {
  fn from(addr: InternetProtocolVersion4Subnet) -> Self {
    Cidr::InternetProtocolVersion4(addr)
  }
}

impl From<InternetProtocolVersion6Subnet> for Cidr {
  fn from(addr: InternetProtocolVersion6Subnet) -> Self {
    Cidr::InternetProtocolVersion6(addr)
  }
}

impl fmt::Display for Cidr {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Cidr::InternetProtocolVersion4(cidr) => write!(f, "{cidr}"),
      Cidr::InternetProtocolVersion6(cidr) => write!(f, "{cidr}"),
    }
  }
}

/// An internet endpoint address.
///
/// `Endpoint` always fully specifies both the address and the port.
///
/// See also ['ListenEndpoint'], which allows not specifying the address
/// in order to listen on a given port on any address.
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub struct Endpoint {
  pub addr: Address,
  pub port: u16,
}

impl Endpoint {
  /// Create an endpoint address from given address and port.
  #[must_use]
  pub const fn new(addr: Address, port: u16) -> Endpoint {
    Endpoint { addr, port }
  }
}

impl From<::core::net::SocketAddr> for Endpoint {
  fn from(x: ::core::net::SocketAddr) -> Endpoint {
    Endpoint {
      addr: x.ip().into(),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV4> for Endpoint {
  fn from(x: ::core::net::SocketAddrV4) -> Endpoint {
    Endpoint {
      addr: (*x.ip()).into(),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV6> for Endpoint {
  fn from(x: ::core::net::SocketAddrV6) -> Endpoint {
    Endpoint {
      addr: (*x.ip()).into(),
      port: x.port(),
    }
  }
}

impl From<Endpoint> for ::core::net::SocketAddr {
  fn from(x: Endpoint) -> ::core::net::SocketAddr {
    ::core::net::SocketAddr::new(x.addr.into(), x.port)
  }
}

impl fmt::Display for Endpoint {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{}:{}", self.addr, self.port)
  }
}

impl<T: Into<Address>> From<(T, u16)> for Endpoint {
  fn from((addr, port): (T, u16)) -> Endpoint {
    Endpoint {
      addr: <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(addr),
      port,
    }
  }
}

/// An internet endpoint address for listening.
///
/// In contrast with [`Endpoint`], `ListenEndpoint` allows not specifying the address,
/// in order to listen on a given port at all our addresses.
///
/// An endpoint can be constructed from a port, in which case the address is unspecified.
#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Default)]
pub struct ListenEndpoint {
  pub addr: Option<Address>,
  pub port: u16,
}

impl ListenEndpoint {
  /// Query whether the endpoint has a specified address and port.
  #[must_use]
  pub const fn is_specified(&self) -> bool {
    self.addr.is_some() && self.port != 0
  }
}

impl From<::core::net::SocketAddr> for ListenEndpoint {
  fn from(x: ::core::net::SocketAddr) -> ListenEndpoint {
    ListenEndpoint {
      addr: Some(x.ip().into()),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV4> for ListenEndpoint {
  fn from(x: ::core::net::SocketAddrV4) -> ListenEndpoint {
    ListenEndpoint {
      addr: Some((*x.ip()).into()),
      port: x.port(),
    }
  }
}

impl From<::core::net::SocketAddrV6> for ListenEndpoint {
  fn from(x: ::core::net::SocketAddrV6) -> ListenEndpoint {
    ListenEndpoint {
      addr: Some((*x.ip()).into()),
      port: x.port(),
    }
  }
}

impl fmt::Display for ListenEndpoint {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self.addr {
      Some(addr) => {
        write!(f, "{}:{}", addr, self.port)
      }
      ::core::option::Option::None => {
        write!(f, "*:{}", self.port)
      }
    }
  }
}

impl From<u16> for ListenEndpoint {
  fn from(port: u16) -> ListenEndpoint {
    ListenEndpoint { addr: None, port }
  }
}

impl From<Endpoint> for ListenEndpoint {
  fn from(endpoint: Endpoint) -> ListenEndpoint {
    ListenEndpoint {
      addr: Some(endpoint.addr),
      port: endpoint.port,
    }
  }
}

impl<T: Into<Address>> From<(T, u16)> for ListenEndpoint {
  fn from((addr, port): (T, u16)) -> ListenEndpoint {
    ListenEndpoint {
      addr: Some(<_ as ::core::convert::Into<
        crate::wire::internet_protocol::Address,
      >>::into(addr)),
      port,
    }
  }
}

/// An IP packet representation.
///
/// This enum abstracts the various versions of IP packets. It either contains an IPv4
/// or IPv6 concrete high-level representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Representation {
  InternetProtocolVersion4(InternetProtocolVersion4Representation),
  InternetProtocolVersion6(InternetProtocolVersion6Representation),
}

impl From<InternetProtocolVersion4Representation> for Representation {
  fn from(repr: InternetProtocolVersion4Representation) -> Representation {
    Representation::InternetProtocolVersion4(repr)
  }
}

impl From<InternetProtocolVersion6Representation> for Representation {
  fn from(repr: InternetProtocolVersion6Representation) -> Representation {
    Representation::InternetProtocolVersion6(repr)
  }
}

/// A read/write wrapper around a generic Internet Protocol packet buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const VER: Field = 0..1;
}

impl<T: AsRef<[u8]>> Packet<T> {
  /// Create a raw octet buffer with an IP packet structure. This packet structure can be either
  /// IPv4 or InternetProtocolVersion6
  #[must_use]
  pub const fn new_unchecked(buffer: T) -> Packet<T> {
    Packet { buffer }
  }

  /// Shorthand for a combination of [new_unchecked] and [check_len].
  ///
  /// [new_unchecked]: #method.new_unchecked
  /// [check_len]: #method.check_len
  pub fn new_checked(buffer: T) -> Result<Packet<T>> {
    let packet = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  /// Ensure that reading the version field of the buffer will not panic if called.
  /// Returns `Err(Error)` if the buffer is too short.
  pub fn check_len(&self) -> Result<()> {
    match { ::core::primitive::bool::then_some(self.buffer.as_ref().len() < field::VER.end, ()) }
    {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => Ok(()),
    }
  }

  /// Consume the packet, returning the underlying buffer
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Returns the version field.
  #[must_use]
  pub fn version(&self) -> u8 {
    let data = self.buffer.as_ref();
    ::core::primitive::u8::wrapping_shr(data[field::VER.start], 4_u32)
  }
}

impl Representation {
  /// Create a new InternetRepresentation, choosing the right IP version for the src/dst addrs.
  ///
  /// # Panics
  ///
  /// Panics if `src_addr` and `dst_addr` are different IP version.
  #[must_use]
  pub fn new(
    src_addr: Address,
    dst_addr: Address,
    next_header: Protocol,
    payload_len: usize,
    hop_limit: u8,
  ) -> Self {
    match (src_addr, dst_addr) {
      (
        Address::InternetProtocolVersion4(src_addr_2),
        Address::InternetProtocolVersion4(dst_addr_2),
      ) => Self::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        src_addr: src_addr_2,
        dst_addr: dst_addr_2,
        next_header,
        payload_len,
        hop_limit,
      }),
      (
        Address::InternetProtocolVersion6(src_addr_3),
        Address::InternetProtocolVersion6(dst_addr_3),
      ) => Self::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        src_addr: src_addr_3,
        dst_addr: dst_addr_3,
        next_header,
        payload_len,
        hop_limit,
      }),
      #[allow(unreachable_patterns)]
      _ => panic!("IP version mismatch: src={src_addr:?} dst={dst_addr:?}"),
    }
  }

  /// Parse an Internet Protocol packet and return an [`InternetRepresentation`](Representation) containing either an Internet
  /// Protocol version 4 or Internet Protocol version 6 packet. Delegates the parsing to the
  /// specific Internet Protocol parsing function. Includes [ChecksumCapabilities] to handle
  /// Internet Protocol version 4 parsing.
  /// Returns `Err(Error)` if the packet does not include a valid IPv4 or IPv6 packet, or if the
  /// specific Internet Protocol version feature is not enabled for the supplied packet
  pub fn parse<T: AsRef<[u8]> + ?Sized>(
    packet: &Packet<&T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<Representation> {
    packet.check_len()?;

    match packet.version() {
      4 => {
        let packet_2 = InternetProtocolVersion4Packet::new_checked(packet.buffer)?;
        let ipv4_repr = InternetProtocolVersion4Representation::parse(&packet_2, checksum_caps)?;
        Ok(Representation::InternetProtocolVersion4(ipv4_repr))
      }
      6 => {
        let packet_3 = InternetProtocolVersion6Packet::new_checked(packet.buffer)?;
        let ipv6_repr = InternetProtocolVersion6Representation::parse(&packet_3)?;
        Ok(Representation::InternetProtocolVersion6(ipv6_repr))
      }
      _ => Err(Error),
    }
  }

  /// Return the protocol version.
  #[must_use]
  pub const fn version(&self) -> Version {
    match *self {
      Representation::InternetProtocolVersion4(_) => Version::InternetProtocolVersion4,
      Representation::InternetProtocolVersion6(_) => Version::InternetProtocolVersion6,
    }
  }

  /// Return the source address.
  #[must_use]
  pub const fn src_addr(&self) -> Address {
    match *self {
      Representation::InternetProtocolVersion4(repr) => {
        Address::InternetProtocolVersion4(repr.src_addr)
      }
      Representation::InternetProtocolVersion6(repr) => {
        Address::InternetProtocolVersion6(repr.src_addr)
      }
    }
  }

  /// Return the destination address.
  #[must_use]
  pub const fn dst_addr(&self) -> Address {
    match *self {
      Representation::InternetProtocolVersion4(repr) => {
        Address::InternetProtocolVersion4(repr.dst_addr)
      }
      Representation::InternetProtocolVersion6(repr) => {
        Address::InternetProtocolVersion6(repr.dst_addr)
      }
    }
  }

  /// Return the next header (protocol).
  #[must_use]
  pub const fn next_header(&self) -> Protocol {
    match *self {
      Representation::InternetProtocolVersion4(repr) => repr.next_header,
      Representation::InternetProtocolVersion6(repr) => repr.next_header,
    }
  }

  /// Return the payload length.
  #[must_use]
  pub const fn payload_len(&self) -> usize {
    match *self {
      Representation::InternetProtocolVersion4(repr) => repr.payload_len,
      Representation::InternetProtocolVersion6(repr) => repr.payload_len,
    }
  }

  /// Set the payload length.
  pub fn set_payload_len(&mut self, length: usize) {
    match self {
      Representation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        payload_len,
        ..
      }) => *payload_len = length,
      Representation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        payload_len,
        ..
      }) => *payload_len = length,
    }
  }

  /// Return the TTL value.
  #[must_use]
  pub const fn hop_limit(&self) -> u8 {
    match *self {
      Representation::InternetProtocolVersion4(InternetProtocolVersion4Representation {
        hop_limit,
        ..
      }) => hop_limit,
      Representation::InternetProtocolVersion6(InternetProtocolVersion6Representation {
        hop_limit,
        ..
      }) => hop_limit,
    }
  }

  /// Return the length of a header that will be emitted from this high-level representation.
  #[must_use]
  pub const fn header_len(&self) -> usize {
    match *self {
      Representation::InternetProtocolVersion4(repr) => repr.buffer_len(),
      Representation::InternetProtocolVersion6(repr) => repr.buffer_len(),
    }
  }

  /// Emit this high-level representation into a buffer.
  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    buffer: T,
    _checksum_caps: &ChecksumCapabilities,
  ) {
    match *self {
      Representation::InternetProtocolVersion4(repr) => repr.emit(
        &mut InternetProtocolVersion4Packet::new_unchecked(buffer),
        _checksum_caps,
      ),
      Representation::InternetProtocolVersion6(repr) => {
        repr.emit(&mut InternetProtocolVersion6Packet::new_unchecked(buffer))
      }
    }
  }

  /// Return the total length of a packet that will be emitted from this
  /// high-level representation.
  ///
  /// This is the same as `repr.buffer_len() + repr.payload_len()`.
  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    self.header_len() + self.payload_len()
  }
}

pub mod checksum {
  use crate::network_byte_order::NetworkEndian;

  use super::*;

  #[must_use]
  const fn propagate_carries(word: u32) -> u16 {
    let sum = (word >> 16) + (word & 0xffff);
    ((sum >> 16) as u16) + (sum as u16)
  }

  /// Compute an RFC 1071 compliant checksum (without the final complement).
  #[must_use]
  pub fn data(data: &[u8]) -> u16 {
    let mut accum: u32 = 0;

    let (chunks, mut rem) = data.as_chunks::<4>();

    for chunk in chunks {
      let val_0 = u16::from_ne_bytes(chunk[..2].try_into().unwrap());
      let val_1 = u16::from_ne_bytes(chunk[2..4].try_into().unwrap());
      accum += <u32 as ::core::convert::From<::core::primitive::u16>>::from(val_0);
      accum += <u32 as ::core::convert::From<::core::primitive::u16>>::from(val_1);
    }

    match { ::core::primitive::bool::then_some(rem.len() >= 2, ()) } {
      ::core::option::Option::Some(()) => {
        let val = u16::from_ne_bytes(rem[..2].try_into().unwrap());
        accum += <u32 as ::core::convert::From<::core::primitive::u16>>::from(val);
        rem = &rem[2..];
      }
      ::core::option::Option::None => {}
    }

    if let Some(&value) = rem.first() {
      accum +=
        <u32 as ::core::convert::From<::core::primitive::u16>>::from(u16::from_ne_bytes([
          value, 0,
        ]));
    }

    let collapsed = propagate_carries(accum);
    u16::to_be(collapsed)
  }

  /// Combine several RFC 1071 compliant checksums.
  #[must_use]
  pub fn combine(checksums: &[u16]) -> u16 {
    let mut accum: u32 = 0;

    for &word in checksums {
      accum += <u32 as ::core::convert::From<::core::primitive::u16>>::from(word);
    }

    propagate_carries(accum)
  }

  #[must_use]
  pub fn pseudo_header_v4(
    src_addr: &InternetProtocolVersion4Address,
    dst_addr: &InternetProtocolVersion4Address,
    next_header: Protocol,
    length: u32,
  ) -> u16 {
    let mut proto_len = [0u8; 4];
    *{
      let [_, _explicit_part, ..] = &mut proto_len;
      _explicit_part
    } = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::internet_protocol::Protocol,
    >>::from(next_header);
    NetworkEndian::write_u16(
      {
        let [_, _, _explicit_part @ ..] = &mut proto_len;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      },
      length as u16,
    );

    combine(&[
      data(&src_addr.octets()),
      data(&dst_addr.octets()),
      data({
        let _explicit_part = &proto_len;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      }),
    ])
  }

  #[must_use]
  pub fn pseudo_header_v6(
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    next_header: Protocol,
    length: u32,
  ) -> u16 {
    let mut proto_len = [0u8; 4];
    *{
      let [_, _explicit_part, ..] = &mut proto_len;
      _explicit_part
    } = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::internet_protocol::Protocol,
    >>::from(next_header);
    NetworkEndian::write_u16(
      {
        let [_, _, _explicit_part @ ..] = &mut proto_len;
        let _explicit_slice: &mut [_] = _explicit_part;
        _explicit_slice
      },
      length as u16,
    );

    combine(&[
      data(&src_addr.octets()),
      data(&dst_addr.octets()),
      data({
        let _explicit_part = &proto_len;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      }),
    ])
  }

  #[must_use]
  pub fn pseudo_header(
    src_addr: &Address,
    dst_addr: &Address,
    next_header: Protocol,
    length: u32,
  ) -> u16 {
    match (src_addr, dst_addr) {
      (
        Address::InternetProtocolVersion4(src_addr_2),
        Address::InternetProtocolVersion4(dst_addr_2),
      ) => pseudo_header_v4(src_addr_2, dst_addr_2, next_header, length),
      (
        Address::InternetProtocolVersion6(src_addr_3),
        Address::InternetProtocolVersion6(dst_addr_3),
      ) => pseudo_header_v6(src_addr_3, dst_addr_3, next_header, length),
      #[allow(unreachable_patterns)]
      _ => unreachable!(),
    }
  }

  pub(crate) fn format_checksum(
    f: &mut fmt::Formatter,
    correct: bool,
    partially_correct: bool,
  ) -> fmt::Result {
    match { ::core::primitive::bool::then_some(!correct, ()) } {
      ::core::option::Option::Some(()) => {
        match ::core::primitive::bool::then_some(partially_correct, ()) {
          ::core::option::Option::Some(()) => {
            write!(f, " (partial checksum correct)")
          }
          ::core::option::Option::None => {
            write!(f, " (checksum incorrect)")
          }
        }
      }
      ::core::option::Option::None => Ok(()),
    }
  }
}

use crate::wire::pretty_print::PrettyIndent;

pub fn pretty_print_ip_payload<T: Into<Representation>>(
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

  let checksum_caps = ChecksumCapabilities::ignored();
  let repr =
    <_ as ::core::convert::Into<crate::wire::internet_protocol::Representation>>::into(ip_repr);

  match repr.next_header() {
    Protocol::InternetControlMessageProtocol => {
      indent.increase(f)?;
      InternetControlMessageProtocolVersion4Packet::<&[u8]>::pretty_print(&payload, f, indent)
    }
    Protocol::UserDatagramProtocol => {
      indent.increase(f)?;

      match UserDatagramProtocolPacket::<&[u8]>::new_checked(payload) {
        Err(err) => write!(f, "{indent}({err})"),
        Ok(udp_packet) => {
          match UserDatagramProtocolRepresentation::parse(
            &udp_packet,
            &repr.src_addr(),
            &repr.dst_addr(),
            &checksum_caps,
          ) {
            Err(err) => write!(f, "{indent}{udp_packet} ({err})"),
            Ok(udp_repr) => {
              write!(
                f,
                "{}{} len={}",
                indent,
                udp_repr,
                udp_packet.payload().len()
              )?;
              let valid = udp_packet.verify_checksum(&repr.src_addr(), &repr.dst_addr());
              let partially_valid =
                udp_packet.verify_partial_checksum(&repr.src_addr(), &repr.dst_addr());

              format_checksum(f, valid, partially_valid)
            }
          }
        }
      }
    }
    Protocol::TransmissionControlProtocol => {
      indent.increase(f)?;

      match TransmissionControlProtocolPacket::<&[u8]>::new_checked(payload) {
        Err(err) => write!(f, "{indent}({err})"),
        Ok(tcp_packet) => {
          match TransmissionControlProtocolRepresentation::parse(
            &tcp_packet,
            &repr.src_addr(),
            &repr.dst_addr(),
            &checksum_caps,
          ) {
            Err(err) => write!(f, "{indent}{tcp_packet} ({err})"),
            Ok(tcp_repr) => {
              write!(f, "{indent}{tcp_repr}")?;
              let valid = tcp_packet.verify_checksum(&repr.src_addr(), &repr.dst_addr());
              let partially_valid =
                tcp_packet.verify_partial_checksum(&repr.src_addr(), &repr.dst_addr());

              format_checksum(f, valid, partially_valid)
            }
          }
        }
      }
    }
    _ => Ok(()),
  }
}

#[cfg(test)]
pub(crate) mod test {
  #![allow(unused)]

  use super::*;
  use crate::wire::{InternetAddress, InternetProtocol, InternetRepresentation, InternetSubnet};
  use crate::wire::{InternetProtocolVersion4Address, InternetProtocolVersion4Representation};

  #[test]
  fn to_prefix_len_ipv4() {
    fn test_eq<A: Into<Address>>(prefix_len: u8, mask: A) {
      assert_eq!(
        Some(prefix_len),
        <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(mask)
          .prefix_len()
      );
    }

    test_eq(0, InternetProtocolVersion4Address::new(0, 0, 0, 0));
    test_eq(1, InternetProtocolVersion4Address::new(128, 0, 0, 0));
    test_eq(2, InternetProtocolVersion4Address::new(192, 0, 0, 0));
    test_eq(3, InternetProtocolVersion4Address::new(224, 0, 0, 0));
    test_eq(4, InternetProtocolVersion4Address::new(240, 0, 0, 0));
    test_eq(5, InternetProtocolVersion4Address::new(248, 0, 0, 0));
    test_eq(6, InternetProtocolVersion4Address::new(252, 0, 0, 0));
    test_eq(7, InternetProtocolVersion4Address::new(254, 0, 0, 0));
    test_eq(8, InternetProtocolVersion4Address::new(255, 0, 0, 0));
    test_eq(9, InternetProtocolVersion4Address::new(255, 128, 0, 0));
    test_eq(10, InternetProtocolVersion4Address::new(255, 192, 0, 0));
    test_eq(11, InternetProtocolVersion4Address::new(255, 224, 0, 0));
    test_eq(12, InternetProtocolVersion4Address::new(255, 240, 0, 0));
    test_eq(13, InternetProtocolVersion4Address::new(255, 248, 0, 0));
    test_eq(14, InternetProtocolVersion4Address::new(255, 252, 0, 0));
    test_eq(15, InternetProtocolVersion4Address::new(255, 254, 0, 0));
    test_eq(16, InternetProtocolVersion4Address::new(255, 255, 0, 0));
    test_eq(17, InternetProtocolVersion4Address::new(255, 255, 128, 0));
    test_eq(18, InternetProtocolVersion4Address::new(255, 255, 192, 0));
    test_eq(19, InternetProtocolVersion4Address::new(255, 255, 224, 0));
    test_eq(20, InternetProtocolVersion4Address::new(255, 255, 240, 0));
    test_eq(21, InternetProtocolVersion4Address::new(255, 255, 248, 0));
    test_eq(22, InternetProtocolVersion4Address::new(255, 255, 252, 0));
    test_eq(23, InternetProtocolVersion4Address::new(255, 255, 254, 0));
    test_eq(24, InternetProtocolVersion4Address::new(255, 255, 255, 0));
    test_eq(25, InternetProtocolVersion4Address::new(255, 255, 255, 128));
    test_eq(26, InternetProtocolVersion4Address::new(255, 255, 255, 192));
    test_eq(27, InternetProtocolVersion4Address::new(255, 255, 255, 224));
    test_eq(28, InternetProtocolVersion4Address::new(255, 255, 255, 240));
    test_eq(29, InternetProtocolVersion4Address::new(255, 255, 255, 248));
    test_eq(30, InternetProtocolVersion4Address::new(255, 255, 255, 252));
    test_eq(31, InternetProtocolVersion4Address::new(255, 255, 255, 254));
    test_eq(32, InternetProtocolVersion4Address::new(255, 255, 255, 255));
  }

  #[test]
  fn to_prefix_len_ipv4_error() {
    assert_eq!(
      None,
      InternetAddress::from(InternetProtocolVersion4Address::new(255, 255, 255, 1)).prefix_len()
    );
  }

  #[test]
  fn to_prefix_len_ipv6() {
    fn test_eq<A: Into<Address>>(prefix_len: u8, mask: A) {
      assert_eq!(
        Some(prefix_len),
        <_ as ::core::convert::Into<crate::wire::internet_protocol::Address>>::into(mask)
          .prefix_len()
      );
    }

    test_eq(
      0,
      InternetProtocolVersion6Address::new(0, 0, 0, 0, 0, 0, 0, 0),
    );
    test_eq(
      128,
      InternetProtocolVersion6Address::new(
        0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
      ),
    );
  }

  #[test]
  fn to_prefix_len_ipv6_error() {
    assert_eq!(
      None,
      InternetAddress::from(InternetProtocolVersion6Address::new(
        0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0, 1
      ))
      .prefix_len()
    );
  }

  #[test]
  fn parse_ipv4_packet() {
    let ipv4_packet_bytes: [u8; 20] = [
      0x45, 0x00, 0x00, 0x14, 0x00, 0x01, 0x40, 0x00, 0x40, 0x01, 0xd2, 0x7c, 0x11, 0x12, 0x13,
      0x14, 0x21, 0x22, 0x23, 0x24,
    ];

    let expected = InternetProtocolVersion4Representation {
      src_addr: crate::wire::internet_protocol_version_4::Address::new(0x11, 0x12, 0x13, 0x14),
      dst_addr: crate::wire::internet_protocol_version_4::Address::new(0x21, 0x22, 0x23, 0x24),
      next_header: Protocol::InternetControlMessageProtocol,
      payload_len: 0,
      hop_limit: 64,
    };

    let packet = Packet::new_unchecked({
      let _explicit_part = &ipv4_packet_bytes;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    let ip_repr =
      InternetRepresentation::parse(&packet, &ChecksumCapabilities::default()).unwrap();
    assert_eq!(ip_repr.version(), Version::InternetProtocolVersion4);

    let InternetRepresentation::InternetProtocolVersion4(ipv4_repr) = ip_repr else {
      panic!("expected InternetProtocolVersion4Representation");
    };

    assert_eq!(ipv4_repr, expected);
    assert_eq!(packet.into_inner(), ipv4_packet_bytes);
  }

  #[test]
  fn parse_ipv4_packet_error() {
    let ipv4_packet_bytes: [u8; 29] = [
      0x45, 0x00, 0x00, 0x1e, 0x01, 0x02, 0x62, 0x03, 0x1a, 0x01, 0xd5, 0x6e, 0x11, 0x12, 0x13,
      0x14, 0x21, 0x22, 0x23, 0x24, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    let packet = Packet::new_unchecked({
      let _explicit_part = &ipv4_packet_bytes;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(ip_repr_result.is_err());
  }

  #[test]
  fn parse_ipv6_packet() {
    let ipv6_packet_bytes: [u8; 52] = [
      0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
      0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff, 0xff,
    ];

    let expected = InternetProtocolVersion6Representation {
      src_addr: crate::wire::internet_protocol_version_6::Address::new(
        0xfe80, 0, 0, 0, 0, 0, 0, 1,
      ),
      dst_addr: crate::wire::internet_protocol_version_6::Address::new(
        0xff02, 0, 0, 0, 0, 0, 0, 1,
      ),
      next_header: Protocol::UserDatagramProtocol,
      payload_len: 12,
      hop_limit: 64,
    };

    let packet = Packet::new_unchecked({
      let _explicit_part = &ipv6_packet_bytes;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    let ip_repr =
      InternetRepresentation::parse(&packet, &ChecksumCapabilities::default()).unwrap();
    assert_eq!(ip_repr.version(), Version::InternetProtocolVersion6);

    let InternetRepresentation::InternetProtocolVersion6(ipv6_repr) = ip_repr else {
      panic!("expected InternetProtocolVersion6Representation");
    };

    assert_eq!(ipv6_repr, expected);
    assert_eq!(packet.into_inner(), ipv6_packet_bytes);
  }

  #[test]
  fn parse_ipv6_packet_error() {
    let ipv6_packet_bytes: [u8; 51] = [
      0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
      0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff,
    ];

    let packet = Packet::new_unchecked({
      let _explicit_part = &ipv6_packet_bytes;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(ip_repr_result.is_err());
  }

  #[test]
  fn parse_packet_too_short() {
    let ip_packet = [0u8; 0];
    let packet_result = Packet::new_checked({
      let _explicit_part = &ip_packet;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    assert!(packet_result.is_err());
  }

  #[test]
  fn parse_packet_invalid_version() {
    let packet_bytes: [u8; 1] = [0xFF];
    let packet = Packet::new_unchecked({
      let _explicit_part = &packet_bytes;
      let _explicit_slice: &[_] = _explicit_part;
      _explicit_slice
    });
    let ip_repr_result = InternetRepresentation::parse(&packet, &ChecksumCapabilities::default());
    assert!(ip_repr_result.is_err());
  }
}
