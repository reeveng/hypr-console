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
# fn main() -> console_core_networking::wire::Result<()> {
use console_core_networking::device::ChecksumCapabilities;
use console_core_networking::wire::*;
let repr = InternetProtocolVersion4Representation {
    src_addr:    InternetProtocolVersion4Address::new(10, 0, 0, 1),
    dst_addr:    InternetProtocolVersion4Address::new(10, 0, 0, 2),
    next_header: InternetProtocol::TransmissionControlProtocol,
    payload_len: 10,
    hop_limit:   64,
};
let checksums = ChecksumCapabilities::default();
let mut buffer = [0; 30]; // 20-byte IPv4 header and 10-byte payload.
let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut buffer);
let Ok(()) = repr.emit(&mut packet, &checksums);

let packet = InternetProtocolVersion4Packet::new_checked(&buffer)?;
let parsed = InternetProtocolVersion4Representation::parse(&packet, &checksums)?;
assert_eq!(repr, parsed);
# Ok(())
# }
```
*/

mod field {
  pub type Field = ::core::ops::Range<u32>;
  pub type Rest = ::core::ops::RangeFrom<u32>;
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
  ETHERNET_HEADER_LEN, EthernetAddress, EthernetFrame, EthernetProtocol, EthernetRepresentation,
};

pub use self::address_resolution_protocol::{
  AddressResolutionProtocolHardware, AddressResolutionProtocolOperation,
  AddressResolutionProtocolPacket, AddressResolutionProtocolRepresentation,
};

pub use self::internet_protocol::checksum;
pub use self::internet_protocol::{
  InternetAddress, InternetEndpoint, InternetListenEndpoint, InternetProtocol,
  InternetRepresentation, InternetSubnet, InternetVersion,
};

pub use self::internet_protocol_version_4::{
  IPV4_HEADER_LEN, IPV4_MIN_MTU, IPV4_MULTICAST_ALL_ROUTERS, IPV4_MULTICAST_ALL_SYSTEMS,
  InternetProtocolVersion4Address, InternetProtocolVersion4FragKey,
  InternetProtocolVersion4Packet, InternetProtocolVersion4Representation,
  InternetProtocolVersion4Subnet,
};

pub(crate) use self::internet_protocol_version_4::InternetProtocolVersion4AddressExt;

pub(crate) use self::internet_protocol_version_6::InternetProtocolVersion6AddressExt;
pub use self::internet_protocol_version_6::{
  IPV6_HEADER_LEN, IPV6_LINK_LOCAL_ALL_MLDV2_ROUTERS, IPV6_LINK_LOCAL_ALL_NODES,
  IPV6_LINK_LOCAL_ALL_ROUTERS, IPV6_LINK_LOCAL_ALL_RPL_NODES, IPV6_MIN_MTU,
  InternetProtocolVersion6Address, InternetProtocolVersion6Packet,
  InternetProtocolVersion6Representation, InternetProtocolVersion6Subnet,
};

pub use self::version_6_option::{
  InternetProtocolVersion6Option, InternetProtocolVersion6OptionFailureType,
  InternetProtocolVersion6OptionRepresentation, InternetProtocolVersion6OptionRouterAlert,
  InternetProtocolVersion6OptionType, InternetProtocolVersion6OptionsIterator,
};

pub use self::version_6_extension_header::{
  InternetProtocolVersion6ExtHeader, InternetProtocolVersion6ExtHeaderRepresentation,
};

pub use self::version_6_fragment::{
  InternetProtocolVersion6FragmentHeader, InternetProtocolVersion6FragmentRepresentation,
};

pub use self::version_6_hop_by_hop::{
  InternetProtocolVersion6HopByHopHeader, InternetProtocolVersion6HopByHopRepresentation,
};

pub use self::version_6_routing::{
  InternetProtocolVersion6RoutingHeader, InternetProtocolVersion6RoutingRepresentation,
  InternetProtocolVersion6RoutingType,
};

pub use self::internet_control_message_protocol_version_4::{
  InternetControlMessageProtocolVersion4DstUnreachable,
  InternetControlMessageProtocolVersion4Message, InternetControlMessageProtocolVersion4Packet,
  InternetControlMessageProtocolVersion4ParamProblem,
  InternetControlMessageProtocolVersion4Redirect,
  InternetControlMessageProtocolVersion4Representation,
  InternetControlMessageProtocolVersion4TimeExceeded,
};

pub use self::internet_group_management_protocol::{
  InternetGroupManagementProtocolPacket, InternetGroupManagementProtocolRepresentation,
  InternetGroupManagementProtocolVersion,
};

pub use self::internet_control_message_protocol_version_6::{
  InternetControlMessageProtocolVersion6DstUnreachable,
  InternetControlMessageProtocolVersion6Message, InternetControlMessageProtocolVersion6Packet,
  InternetControlMessageProtocolVersion6ParamProblem,
  InternetControlMessageProtocolVersion6Representation,
  InternetControlMessageProtocolVersion6TimeExceeded,
};

pub use self::internet_control_message_protocol::InternetControlMessageProtocolRepresentation;

pub use self::neighbor_discovery::{
  NeighborDiscoveryNeighborFlags, NeighborDiscoveryRepresentation, NeighborDiscoveryRouterFlags,
};

pub use self::neighbor_discovery_option::{
  NeighborDiscoveryOption, NeighborDiscoveryOptionRepresentation, NeighborDiscoveryOptionType,
  NeighborDiscoveryPrefixInfoFlags, NeighborDiscoveryPrefixInformation,
  NeighborDiscoveryRedirectedHeader,
};

pub use self::multicast_listener_discovery::{
  MulticastListenerDiscoveryAddressRecord, MulticastListenerDiscoveryAddressRecordRepresentation,
  MulticastListenerDiscoveryRecordType, MulticastListenerDiscoveryRepresentation,
};

pub use self::user_datagram_protocol::{
  UDP_HEADER_LEN, UserDatagramProtocolPacket, UserDatagramProtocolRepresentation,
};

pub use self::transmission_control_protocol::{
  TCP_HEADER_LEN, TransmissionControlProtocolControl, TransmissionControlProtocolOption,
  TransmissionControlProtocolPacket, TransmissionControlProtocolRepresentation,
  TransmissionControlProtocolSeqNumber, TransmissionControlProtocolTimestampGenerator,
  TransmissionControlProtocolTimestampRepresentation,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error;

impl core::error::Error for Error {}

impl fmt::Display for Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "wire::Error")
  }
}

pub type Result<T> = core::result::Result<T, Error>;

fn check_received_checksum(
  policy: crate::device::Checksum,
  verify: impl FnOnce() -> core::result::Result<
    crate::explicit_answers::ChecksumValidity,
    console_core_never::Never,
  >,
) -> Result<()> {
  use crate::explicit_answers::{ChecksumComputation, ChecksumValidity};

  let Ok(computation) = policy.rx();

  match computation {
    ChecksumComputation::Skipped => Ok(()),
    ChecksumComputation::Computed => {
      let Ok(validity) = verify();

      match validity {
        ChecksumValidity::Valid => Ok(()),
        ChecksumValidity::Invalid => Err(Error),
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareAddress {
  Internet,
  Ethernet(EthernetAddress),
}

#[cfg(test)]
impl Default for HardwareAddress {
  fn default() -> Self {
    Self::Ethernet(EthernetAddress::default())
  }
}

impl HardwareAddress {
  pub const fn as_bytes(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    Ok(match self {
      HardwareAddress::Internet => &[],
      HardwareAddress::Ethernet(addr) => {
        let Ok(bytes) = addr.as_bytes();

        bytes
      }
    })
  }

  pub fn is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    match self {
      HardwareAddress::Internet => Ok(crate::explicit_answers::Unicast::Other),
      HardwareAddress::Ethernet(addr) => addr.is_unicast(),
    }
  }

  pub fn is_broadcast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Broadcast, console_core_never::Never> {
    match self {
      HardwareAddress::Internet => Ok(crate::explicit_answers::Broadcast::Other),
      HardwareAddress::Ethernet(addr) => addr.is_broadcast(),
    }
  }

  pub fn as_eui_64(&self) -> core::result::Result<Option<[u8; 8]>, console_core_never::Never> {
    Ok(match self {
      HardwareAddress::Internet => None,
      HardwareAddress::Ethernet(ethernet) => {
        let Ok(eui_64) = ethernet.as_eui_64();

        eui_64
      }
    })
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

pub const MAX_HARDWARE_ADDRESS_LEN: u32 = 6;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct RawHardwareAddress {
  len: u8,
  data: [u8; 6],
}

impl RawHardwareAddress {
  pub fn from_bytes(addr: &[u8]) -> core::result::Result<Self, console_core_never::Never> {
    let mut data = [0u8; 6];
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(
          &mut data,
          ..{
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(addr.len());
            length
          },
        );
        part
      },
      addr,
    );

    Ok(Self {
      len: match console_core_number_conversion::wrapped::<_, u8>({
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(addr.len());
        length
      }) {
        Ok(converted_position) => converted_position,
      },
      data,
    })
  }

  pub fn as_bytes(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    crate::slice_storage::region(&self.data, ..u32::from(self.len))
  }

  #[allow(
    clippy::len_without_is_empty,
    reason = "is_empty returns the typed Emptiness state required by the interface"
  )]
  pub fn len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(u32::from(self.len))
  }

  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    crate::explicit_answers::Emptiness::of_count(u64::from(self.len))
  }

  pub fn parse(&self, medium: Medium) -> Result<HardwareAddress> {
    match medium {
      Medium::Ethernet => {
        {
          let match_value = {
            let Ok(length) = self.len();
            length.cmp(&6)
          };

          match match_value {
            core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
              return Err(Error);
            }
            core::cmp::Ordering::Equal => {}
          }
        }

        let Ok(bytes) = self.as_bytes();
        let Ok(ethernet_address) = EthernetAddress::from_bytes(bytes);

        Ok(HardwareAddress::Ethernet(ethernet_address))
      }
      Medium::Internet => Err(Error),
    }
  }
}

impl core::fmt::Display for RawHardwareAddress {
  fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
    let Ok(bytes) = self.as_bytes();

    for (i, &b) in bytes.iter().enumerate() {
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
    let Ok(bytes) = addr.as_bytes();
    let Ok(raw_hardware_address) = Self::from_bytes(bytes);

    raw_hardware_address
  }
}

impl From<HardwareAddress> for RawHardwareAddress {
  fn from(addr: HardwareAddress) -> Self {
    let Ok(bytes) = addr.as_bytes();
    let Ok(raw_hardware_address) = Self::from_bytes(bytes);

    raw_hardware_address
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_ethernet_hardware_address() {
    let Ok(address) = RawHardwareAddress::from_bytes(&[0; 6]);
    assert_eq!(
      address.parse(Medium::Ethernet),
      Ok(HardwareAddress::Ethernet(EthernetAddress([0; 6])))
    );
    let Ok(short) = RawHardwareAddress::from_bytes(&[1; 5]);
    assert_eq!(short.parse(Medium::Ethernet), Err(Error));
  }
}
