/*! Low-level packet access and construction.

The `wire` module deals with the packet *representation*. It provides two levels
of functionality.

 * First, it provides functions to extract fields from sequences of octets,
   and to insert fields into sequences of octets. This happens `Packet` family of
   structures, e.g. [EthernetFrame] or [InternetProtocolVersion4Packet].
 * Second, in cases where the space of valid field values is much smaller than the space
   of possible field values, it provides a compact, high-level representation
   of packet data that can be parsed from and emitted into a sequence of octets.
   This happens through the `Representation` family of structs and enums, e.g. [AddressResolutionProtocolRepresentation] or [InternetProtocolVersion4Representation].

[EthernetFrame]: struct.EthernetFrame.html
[InternetProtocolVersion4Packet]: struct.InternetProtocolVersion4Packet.html
[AddressResolutionProtocolRepresentation]: enum.AddressResolutionProtocolRepresentation.html
[InternetProtocolVersion4Representation]: struct.InternetProtocolVersion4Representation.html

The functions in the `wire` module are designed for use together with `-Cpanic=abort`.

The `Packet` family of data structures guarantees that, if the `Packet::check_len()` method
returned `Ok(())`, then no accessor or setter method will panic; however, the guarantee
provided by `Packet::check_len()` may no longer hold after changing certain fields,
which are listed in the documentation for the specific packet.

The `Packet::new_checked` method is a shorthand for a combination of `Packet::new_unchecked`
and `Packet::check_len`.
When parsing untrusted input, it is *necessary* to use `Packet::new_checked()`;
so long as the buffer is not modified, no accessor will fail.
When emitting output, though, it is *incorrect* to use `Packet::new_checked()`;
the length check is likely to succeed on a zeroed buffer, but fail on a buffer
filled with data from a previous packet, such as when reusing buffers, resulting
in nondeterministic panics with some network devices but not others.
The buffer length for emission is not calculated by the `Packet` layer.

In the `Representation` family of data structures, the `Representation::parse()` method never panics
as long as `Packet::new_checked()` (or `Packet::check_len()`) has succeeded, and
the `Representation::emit()` method never panics as long as the underlying buffer is exactly
`Representation::buffer_len()` octets long.

# Examples

To emit an IP packet header into an octet buffer, and then parse it back:

```rust
# #[cfg(feature = "proto-internet_protocol_version_4")]
# {
use console_core_networking::device::ChecksumCapabilities;
use console_core_networking::wire::*;
let repr = InternetProtocolVersion4Representation {
    src_addr:    InternetProtocolVersion4Address::new(10, 0, 0, 1),
    dst_addr:    InternetProtocolVersion4Address::new(10, 0, 0, 2),
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 10,
    hop_limit:   64,
};
let mut buffer = vec![0; repr.buffer_len() + repr.payload_len];
{ // emission
    let mut packet = InternetProtocolVersion4Packet::new_unchecked(&mut buffer);
    repr.emit(&mut packet, &ChecksumCapabilities::default());
}
{ // parsing
    let packet = InternetProtocolVersion4Packet::new_checked(&buffer)
                            .expect("truncated packet");
    let parsed = InternetProtocolVersion4Representation::parse(&packet, &ChecksumCapabilities::default())
                          .expect("malformed packet");
    assert_eq!(repr, parsed);
}
# }
```
*/

mod field {
  pub type Field = ::core::ops::Range<usize>;
  pub type Rest = ::core::ops::RangeFrom<usize>;
}

pub mod pretty_print;

mod address_resolution_protocol;
mod ethernet;
mod internet_control_message_protocol;
mod internet_control_message_protocol_version_4;
mod internet_control_message_protocol_version_6;
mod internet_group_management_protocol;
pub(crate) mod internet_protocol;
pub(crate) mod internet_protocol_version_4;
pub(crate) mod internet_protocol_version_6;
mod multicast_listener_discovery;
mod neighbor_discovery;
mod neighbor_discovery_option;
mod transmission_control_protocol;
mod user_datagram_protocol;
mod version_6_extension_header;
mod version_6_fragment;
mod version_6_hop_by_hop;
mod version_6_option;
mod version_6_routing;

use core::fmt;

use crate::device::Medium;

pub use self::pretty_print::PrettyPrinter;

pub use self::ethernet::{
  Address as EthernetAddress, EtherType as EthernetProtocol, Frame as EthernetFrame,
  HEADER_LEN as ETHERNET_HEADER_LEN, Representation as EthernetRepresentation,
};

pub use self::address_resolution_protocol::{
  Hardware as AddressResolutionProtocolHardware, Operation as AddressResolutionProtocolOperation,
  Packet as AddressResolutionProtocolPacket,
  Representation as AddressResolutionProtocolRepresentation,
};

pub use self::internet_protocol::checksum;
pub use self::internet_protocol::{
  Address as InternetAddress, Cidr as InternetSubnet, Endpoint as InternetEndpoint,
  ListenEndpoint as InternetListenEndpoint, Protocol as InternetProtocol,
  Representation as InternetRepresentation, Version as InternetVersion,
};

pub use self::internet_protocol_version_4::{
  Address as InternetProtocolVersion4Address, Cidr as InternetProtocolVersion4Subnet,
  HEADER_LEN as IPV4_HEADER_LEN, Key as InternetProtocolVersion4FragKey, MIN_MTU as IPV4_MIN_MTU,
  MULTICAST_ALL_ROUTERS as IPV4_MULTICAST_ALL_ROUTERS,
  MULTICAST_ALL_SYSTEMS as IPV4_MULTICAST_ALL_SYSTEMS, Packet as InternetProtocolVersion4Packet,
  Representation as InternetProtocolVersion4Representation,
};

pub(crate) use self::internet_protocol_version_4::AddressExt as InternetProtocolVersion4AddressExt;

pub use self::internet_protocol_version_6::{
  Address as InternetProtocolVersion6Address, Cidr as InternetProtocolVersion6Subnet,
  HEADER_LEN as IPV6_HEADER_LEN,
  LINK_LOCAL_ALL_MLDV2_ROUTERS as IPV6_LINK_LOCAL_ALL_MLDV2_ROUTERS,
  LINK_LOCAL_ALL_NODES as IPV6_LINK_LOCAL_ALL_NODES,
  LINK_LOCAL_ALL_ROUTERS as IPV6_LINK_LOCAL_ALL_ROUTERS,
  LINK_LOCAL_ALL_RPL_NODES as IPV6_LINK_LOCAL_ALL_RPL_NODES, MIN_MTU as IPV6_MIN_MTU,
  Packet as InternetProtocolVersion6Packet,
  Representation as InternetProtocolVersion6Representation,
};
pub(crate) use self::internet_protocol_version_6::{
  AddressExt as InternetProtocolVersion6AddressExt,
  MulticastScope as InternetProtocolVersion6MulticastScope,
};

pub use self::version_6_option::{
  FailureType as InternetProtocolVersion6OptionFailureType, InternetProtocolVersion6Option,
  InternetProtocolVersion6OptionsIterator,
  Representation as InternetProtocolVersion6OptionRepresentation,
  RouterAlert as InternetProtocolVersion6OptionRouterAlert,
  Type as InternetProtocolVersion6OptionType,
};

pub use self::version_6_extension_header::{
  Header as InternetProtocolVersion6ExtHeader,
  Representation as InternetProtocolVersion6ExtHeaderRepresentation,
};

pub use self::version_6_fragment::{
  Header as InternetProtocolVersion6FragmentHeader,
  Representation as InternetProtocolVersion6FragmentRepresentation,
};

pub use self::version_6_hop_by_hop::{
  Header as InternetProtocolVersion6HopByHopHeader,
  Representation as InternetProtocolVersion6HopByHopRepresentation,
};

pub use self::version_6_routing::{
  Header as InternetProtocolVersion6RoutingHeader,
  Representation as InternetProtocolVersion6RoutingRepresentation,
  Type as InternetProtocolVersion6RoutingType,
};

pub use self::internet_control_message_protocol_version_4::{
  DstUnreachable as InternetControlMessageProtocolVersion4DstUnreachable,
  Message as InternetControlMessageProtocolVersion4Message,
  Packet as InternetControlMessageProtocolVersion4Packet,
  ParamProblem as InternetControlMessageProtocolVersion4ParamProblem,
  Redirect as InternetControlMessageProtocolVersion4Redirect,
  Representation as InternetControlMessageProtocolVersion4Representation,
  TimeExceeded as InternetControlMessageProtocolVersion4TimeExceeded,
};

pub use self::internet_group_management_protocol::{
  InternetGroupManagementProtocolVersion, Packet as InternetGroupManagementProtocolPacket,
  Representation as InternetGroupManagementProtocolRepresentation,
};

pub use self::internet_control_message_protocol_version_6::{
  DstUnreachable as InternetControlMessageProtocolVersion6DstUnreachable,
  Message as InternetControlMessageProtocolVersion6Message,
  Packet as InternetControlMessageProtocolVersion6Packet,
  ParamProblem as InternetControlMessageProtocolVersion6ParamProblem,
  Representation as InternetControlMessageProtocolVersion6Representation,
  TimeExceeded as InternetControlMessageProtocolVersion6TimeExceeded,
};

pub use self::internet_control_message_protocol::Representation as InternetControlMessageProtocolRepresentation;

pub use self::neighbor_discovery::{
  NeighborFlags as NeighborDiscoveryNeighborFlags,
  Representation as NeighborDiscoveryRepresentation, RouterFlags as NeighborDiscoveryRouterFlags,
};

pub use self::neighbor_discovery_option::{
  NeighborDiscoveryOption, PrefixInfoFlags as NeighborDiscoveryPrefixInfoFlags,
  PrefixInformation as NeighborDiscoveryPrefixInformation,
  RedirectedHeader as NeighborDiscoveryRedirectedHeader,
  Representation as NeighborDiscoveryOptionRepresentation, Type as NeighborDiscoveryOptionType,
};

pub use self::multicast_listener_discovery::{
  AddressRecord as MulticastListenerDiscoveryAddressRecord,
  AddressRecordRepresentation as MulticastListenerDiscoveryAddressRecordRepresentation,
  RecordType as MulticastListenerDiscoveryRecordType,
  Representation as MulticastListenerDiscoveryRepresentation,
};

pub use self::user_datagram_protocol::{
  HEADER_LEN as UDP_HEADER_LEN, Packet as UserDatagramProtocolPacket,
  Representation as UserDatagramProtocolRepresentation,
};

pub use self::transmission_control_protocol::{
  Control as TransmissionControlProtocolControl, HEADER_LEN as TCP_HEADER_LEN,
  Packet as TransmissionControlProtocolPacket,
  Representation as TransmissionControlProtocolRepresentation,
  SeqNumber as TransmissionControlProtocolSeqNumber, TransmissionControlProtocolOption,
  TransmissionControlProtocolTimestampGenerator,
  TransmissionControlProtocolTimestampRepresentation,
};

/// Parsing a packet failed.
///
/// Either it is malformed, or it is not supported by smoltcp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error;

impl core::error::Error for Error {}

impl fmt::Display for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "wire::Error")
  }
}

pub type Result<T> = core::result::Result<T, Error>;

/// Representation of an hardware address, such as an Ethernet address or an IEEE802.15.4 address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareAddress {
  Internet,
  Ethernet(EthernetAddress),
}

#[cfg(test)]
impl Default for HardwareAddress {
  fn default() -> Self {
    #![allow(unreachable_code)]
    {
      return Self::Ethernet(EthernetAddress::default());
    }

    {
      return Self::Internet;
    }
  }
}

impl HardwareAddress {
  #[must_use]
  pub const fn as_bytes(&self) -> &[u8] {
    match self {
      HardwareAddress::Internet => unreachable!(),
      HardwareAddress::Ethernet(addr) => addr.as_bytes(),
    }
  }

  /// Query whether the address is an unicast address.
  #[must_use]
  pub fn is_unicast(&self) -> bool {
    match self {
      HardwareAddress::Internet => unreachable!(),
      HardwareAddress::Ethernet(addr) => addr.is_unicast(),
    }
  }

  /// Query whether the address is a broadcast address.
  #[must_use]
  pub fn is_broadcast(&self) -> bool {
    match self {
      HardwareAddress::Internet => unreachable!(),
      HardwareAddress::Ethernet(addr) => addr.is_broadcast(),
    }
  }

  #[must_use]
  pub(crate) fn ethernet_or_panic(&self) -> EthernetAddress {
    match self {
      HardwareAddress::Ethernet(addr) => *addr,
      #[allow(unreachable_patterns)]
      _ => panic!("HardwareAddress is not Ethernet."),
    }
  }

  #[inline]
  #[must_use]
  pub(crate) fn medium(&self) -> Medium {
    match self {
      HardwareAddress::Internet => Medium::Internet,
      HardwareAddress::Ethernet(_) => Medium::Ethernet,
    }
  }

  #[must_use]
  pub fn as_eui_64(&self) -> Option<[u8; 8]> {
    match self {
      HardwareAddress::Internet => None,
      HardwareAddress::Ethernet(ethernet) => ethernet.as_eui_64(),
    }
  }
}

impl core::fmt::Display for HardwareAddress {
  fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
    match self {
      HardwareAddress::Internet => write!(f, "no hardware addr"),
      HardwareAddress::Ethernet(addr) => write!(f, "{addr}"),
    }
  }
}

impl From<EthernetAddress> for HardwareAddress {
  fn from(addr: EthernetAddress) -> Self {
    HardwareAddress::Ethernet(addr)
  }
}

pub const MAX_HARDWARE_ADDRESS_LEN: usize = 6;

/// Unparsed hardware address.
///
/// Used to make NDISC parsing agnostic of the hardware medium in use.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct RawHardwareAddress {
  len: u8,
  data: [u8; MAX_HARDWARE_ADDRESS_LEN],
}

impl RawHardwareAddress {
  /// Create a new `RawHardwareAddress` from a byte slice.
  ///
  /// # Panics
  /// Panics if `addr.len() > MAX_HARDWARE_ADDRESS_LEN`.
  #[must_use]
  pub fn from_bytes(addr: &[u8]) -> Self {
    let mut data = [0u8; MAX_HARDWARE_ADDRESS_LEN];
    data[..addr.len()].copy_from_slice(addr);

    Self {
      len: addr.len() as u8,
      data,
    }
  }

  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.data[..<usize as ::core::convert::From<::core::primitive::u8>>::from(self.len)]
  }

  #[must_use]
  pub const fn len(&self) -> usize {
    self.len as usize
  }

  #[must_use]
  pub const fn is_empty(&self) -> bool {
    self.len == 0
  }

  pub fn parse(&self, medium: Medium) -> Result<HardwareAddress> {
    match medium {
      Medium::Ethernet => {
        match { ::core::primitive::bool::then_some(self.len() != 6, ()) } {
          ::core::option::Option::Some(()) => {
            return Err(Error);
          }
          ::core::option::Option::None => {}
        }

        Ok(HardwareAddress::Ethernet(EthernetAddress::from_bytes(
          self.as_bytes(),
        )))
      }
      Medium::Internet => unreachable!(),
    }
  }
}

impl core::fmt::Display for RawHardwareAddress {
  fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
    for (i, &b) in self.as_bytes().iter().enumerate() {
      match i {
        0 => {}
        _ => {
          write!(f, ":")?;
        }
      }

      write!(f, "{b:02x}")?;
    }

    Ok(())
  }
}

impl From<EthernetAddress> for RawHardwareAddress {
  fn from(addr: EthernetAddress) -> Self {
    Self::from_bytes(addr.as_bytes())
  }
}

impl From<HardwareAddress> for RawHardwareAddress {
  fn from(addr: HardwareAddress) -> Self {
    Self::from_bytes(addr.as_bytes())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_ethernet_hardware_address() {
    let address = RawHardwareAddress::from_bytes(&[0; 6]);
    assert_eq!(
      address.parse(Medium::Ethernet),
      Ok(HardwareAddress::Ethernet(EthernetAddress([0; 6])))
    );
    let short = RawHardwareAddress::from_bytes(&[1; 5]);
    assert_eq!(short.parse(Medium::Ethernet), Err(Error));
  }
}
