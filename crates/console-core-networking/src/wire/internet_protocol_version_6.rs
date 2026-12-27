use console_core_arithmetic::WithinLimitsSubtract;
use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::wire::HardwareAddress;
use crate::wire::internet_protocol::pretty_print_ip_payload;

use super::InternetProtocol;

pub const IPV6_MIN_MTU: u32 = 1280;

pub const IPV6_LINK_LOCAL_ALL_NODES: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 1);

pub const IPV6_LINK_LOCAL_ALL_ROUTERS: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 2);

pub const IPV6_LINK_LOCAL_ALL_MLDV2_ROUTERS: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 0x16);

pub const IPV6_LINK_LOCAL_ALL_RPL_NODES: InternetProtocolVersion6Address =
  InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 0x1a);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InternetProtocolVersion6MulticastScope {
  InterfaceLocal,
  LinkLocal,
  AdminLocal,
  SiteLocal,
  OrganizationLocal,
  Global,
  Unknown,
}

impl From<InternetProtocolVersion6MulticastScope> for u8 {
  fn from(scope: InternetProtocolVersion6MulticastScope) -> Self {
    match scope {
      InternetProtocolVersion6MulticastScope::InterfaceLocal => 0x1,
      InternetProtocolVersion6MulticastScope::LinkLocal => 0x2,
      InternetProtocolVersion6MulticastScope::AdminLocal => 0x4,
      InternetProtocolVersion6MulticastScope::SiteLocal => 0x5,
      InternetProtocolVersion6MulticastScope::OrganizationLocal => 0x8,
      InternetProtocolVersion6MulticastScope::Global => 0xE,
      InternetProtocolVersion6MulticastScope::Unknown => 0xFF,
    }
  }
}

impl From<u8> for InternetProtocolVersion6MulticastScope {
  fn from(value: u8) -> Self {
    match value {
      0x1 => Self::InterfaceLocal,
      0x2 => Self::LinkLocal,
      0x4 => Self::AdminLocal,
      0x5 => Self::SiteLocal,
      0x8 => Self::OrganizationLocal,
      0xE => Self::Global,
      _ => Self::Unknown,
    }
  }
}

pub type InternetProtocolVersion6Address = core::net::Ipv6Addr;

pub(crate) trait InternetProtocolVersion6AddressExt {
  fn from_link_prefix(
    link_prefix: &InternetProtocolVersion6Subnet,
    interface_identifier: HardwareAddress,
  ) -> Option<InternetProtocolVersion6Address>;

  fn x_is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never>;

  fn is_global_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::GlobalUnicast, console_core_never::Never>;

  fn is_link_local(
    &self,
  ) -> core::result::Result<crate::explicit_answers::LinkLocal, console_core_never::Never>;

  fn mask(&self, mask: u8) -> [u8; 16];

  fn solicited_node(&self) -> InternetProtocolVersion6Address;

  fn x_multicast_scope(&self) -> InternetProtocolVersion6MulticastScope;

  #[cfg(test)]
  fn is_solicited_node_multicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::SolicitedNode, console_core_never::Never>;

  fn prefix_len(&self) -> Option<u8>;
}

impl InternetProtocolVersion6AddressExt for InternetProtocolVersion6Address {
  fn from_link_prefix(
    link_prefix: &InternetProtocolVersion6Subnet,
    interface_identifier: HardwareAddress,
  ) -> Option<InternetProtocolVersion6Address> {
    let Ok(eui_64) = interface_identifier.as_eui_64();

    match eui_64 {
      Some(eui64) => {
        {
          let match_value = {
            let Ok(prefix_len) = link_prefix.prefix_len();
            crate::explicit_answers::Flag::from(prefix_len != 64)
          };

          match match_value {
            crate::explicit_answers::Flag::Set => {
              return None;
            }
            crate::explicit_answers::Flag::Clear => {}
          }
        }

        let mut bytes = [0; 16];
        let Ok(address) = link_prefix.address();
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(&mut bytes, 0..8);
            part
          },
          &address.octets(),
        );
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(&mut bytes, 8..16);
            part
          },
          &eui64,
        );
        Some(InternetProtocolVersion6Address::from_octets(bytes))
      }
      None => None,
    }
  }

  fn x_is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    Ok(crate::explicit_answers::Unicast::from(
      !(self.is_multicast() || self.is_unspecified()),
    ))
  }

  fn is_global_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::GlobalUnicast, console_core_never::Never> {
    Ok(crate::explicit_answers::GlobalUnicast::from(
      u8::wrapping_shr(
        {
          let [byte, ..] = self.octets();
          byte
        },
        5_u32,
      ) == 0b001,
    ))
  }

  fn is_link_local(
    &self,
  ) -> core::result::Result<crate::explicit_answers::LinkLocal, console_core_never::Never> {
    Ok(crate::explicit_answers::LinkLocal::from(
      self
        .octets()
        .starts_with(&[0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    ))
  }

  fn mask(&self, mask: u8) -> [u8; 16] {
    let bits = u32::from(mask.min(128));
    let host = 128_u32.within_limits_subtract(bits);
    let prefix = match u128::MAX.checked_shl(host) {
      Some(option_value) => option_value,
      None => 0,
    };

    (self.to_bits() & prefix).to_be_bytes()
  }

  fn solicited_node(&self) -> InternetProtocolVersion6Address {
    let Ok(unicast) = self.x_is_unicast();
    assert_eq!(unicast, crate::explicit_answers::Unicast::Unicast);
    let o = self.octets();
    InternetProtocolVersion6Address::from([
      0xff,
      0x02,
      0x00,
      0x00,
      0x00,
      0x00,
      0x00,
      0x00,
      0x00,
      0x00,
      0x00,
      0x01,
      0xFF,
      match o {
        [_, _, _, _, _, _, _, _, _, _, _, _, _, _explicit_element, ..] => _explicit_element,
      },
      match o {
        [
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _explicit_element,
          ..,
        ] => _explicit_element,
      },
      match o {
        [
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _,
          _explicit_element,
          ..,
        ] => _explicit_element,
      },
    ])
  }

  fn x_multicast_scope(&self) -> InternetProtocolVersion6MulticastScope {
    match crate::explicit_answers::Flag::from(self.is_multicast()) {
      crate::explicit_answers::Flag::Set => {
        return InternetProtocolVersion6MulticastScope::from(
          {
            let [_, byte, ..] = self.octets();
            byte
          } & 0b1111,
        );
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    {
      let Ok(link_local) = self.is_link_local();

      match link_local {
        crate::explicit_answers::LinkLocal::LinkLocal => {
          InternetProtocolVersion6MulticastScope::LinkLocal
        }
        crate::explicit_answers::LinkLocal::Other => {
          let match_value = {
            let Ok(global_unicast) = self.is_global_unicast();
            crate::explicit_answers::Flag::from(
              self.is_unique_local()
                || matches!(
                  global_unicast,
                  crate::explicit_answers::GlobalUnicast::Global
                ),
            )
          };

          match match_value {
            crate::explicit_answers::Flag::Set => InternetProtocolVersion6MulticastScope::Global,
            crate::explicit_answers::Flag::Clear => {
              InternetProtocolVersion6MulticastScope::Unknown
            }
          }
        }
      }
    }
  }

  #[cfg(test)]
  fn is_solicited_node_multicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::SolicitedNode, console_core_never::Never> {
    Ok(crate::explicit_answers::SolicitedNode::from(
      self.octets().starts_with(&[
        0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF,
      ]),
    ))
  }

  fn prefix_len(&self) -> Option<u8> {
    let bits = self.to_bits();
    let prefix = bits.leading_ones();
    let Ok(length) = console_core_number_conversion::fitted::<_, u8>(prefix);
    (bits.count_ones() == prefix).then_some(length)
  }
}

#[derive(Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub struct InternetProtocolVersion6Subnet {
  address: InternetProtocolVersion6Address,
  prefix_len: u8,
}

impl InternetProtocolVersion6Subnet {
  pub const SOLICITED_NODE_PREFIX: InternetProtocolVersion6Subnet =
    InternetProtocolVersion6Subnet {
      address: InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 1, 0xff00, 0),
      prefix_len: 104,
    };

  pub const LINK_LOCAL_PREFIX: InternetProtocolVersion6Subnet = InternetProtocolVersion6Subnet {
    address: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 0),
    prefix_len: 10,
  };

  #[doc = "Construct a subnet, limiting the prefix to the 128 available address bits."]
  pub const fn new(
    address: InternetProtocolVersion6Address,
    requested_prefix: u8,
  ) -> core::result::Result<InternetProtocolVersion6Subnet, console_core_never::Never> {
    let prefix_len = match requested_prefix {
      0..=128 => requested_prefix,
      129.. => 128,
    };

    Ok(InternetProtocolVersion6Subnet {
      address,
      prefix_len,
    })
  }

  pub fn from_link_prefix(
    link_prefix: &InternetProtocolVersion6Subnet,
    interface_identifier: HardwareAddress,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Ok(
      InternetProtocolVersion6Address::from_link_prefix(link_prefix, interface_identifier).map(
        |address| {
          let Ok(prefix_len) = link_prefix.prefix_len();
          let Ok(cidr) = Self::new(address, prefix_len);

          cidr
        },
      ),
    )
  }

  pub const fn address(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    Ok(self.address)
  }

  pub const fn prefix_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    Ok(self.prefix_len)
  }

  pub fn contains_addr(
    &self,
    addr: &InternetProtocolVersion6Address,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    match self.prefix_len {
      0 => {
        return Ok(crate::explicit_answers::Membership::Contained);
      }
      _ => {}
    }

    Ok(crate::explicit_answers::Membership::from(
      self.address.mask(self.prefix_len) == addr.mask(self.prefix_len),
    ))
  }

  pub fn contains_subnet(
    &self,
    subnet: &InternetProtocolVersion6Subnet,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    Ok(crate::explicit_answers::Membership::from(
      self.prefix_len <= subnet.prefix_len
        && matches!(
          {
            let Ok(explicit_value) = self.contains_addr(&subnet.address);
            explicit_value
          },
          crate::explicit_answers::Membership::Contained
        ),
    ))
  }
}

impl fmt::Display for InternetProtocolVersion6Subnet {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{}/{}", self.address, self.prefix_len)
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InternetProtocolVersion6Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const VER_TC_FLOW: Field = 0..4;

  pub const LENGTH: Field = 4..6;

  pub const NXT_HDR: u32 = 6;

  pub const HOP_LIMIT: u32 = 7;

  pub const SRC_ADDR: Field = 8..24;

  pub const DST_ADDR: Field = 24..40;
}

pub const IPV6_HEADER_LEN: u32 = field::DST_ADDR.end;

impl<T: AsRef<[u8]>> InternetProtocolVersion6Packet<T> {
  #[inline]
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetProtocolVersion6Packet<T>, console_core_never::Never> {
    Ok(InternetProtocolVersion6Packet { buffer })
  }

  #[inline]
  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion6Packet<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  #[inline]
  pub fn check_len(&self) -> Result<()> {
    let len = {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
      length
    };

    match crate::explicit_answers::Flag::from(
      len < field::DST_ADDR.end
        || len < {
          let Ok(explicit_value) = self.total_len();
          explicit_value
        },
    ) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  #[inline]
  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub const fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::DST_ADDR.end)
  }

  #[inline]
  pub fn version(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::VER_TC_FLOW.start);
        byte
      },
      4_u32,
    ))
  }

  #[inline]
  pub fn traffic_class(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(
      match console_core_number_conversion::wrapped::<_, u8>(u16::wrapping_shr(
        {
          let Ok(explicit_value) = NetworkEndian::read_u16({
            let Ok(part) = crate::slice_storage::region(data, 0..2);
            part
          });
          explicit_value
        } & 0x0ff0,
        4_u32,
      )) {
        Ok(converted_position) => converted_position,
      },
    )
  }

  #[inline]
  pub fn flow_label(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(u24) = NetworkEndian::read_u24({
      let Ok(part) = crate::slice_storage::region(data, 1..4);
      part
    });

    Ok(u24 & 0x000fffff)
  }

  #[inline]
  pub fn payload_len(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::LENGTH);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn total_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let Ok(payload_len) = self.payload_len();

    Ok(header_len.wrapping_add(u32::from(payload_len)))
  }

  #[inline]
  pub fn next_header(&self) -> core::result::Result<InternetProtocol, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocol::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::NXT_HDR);
      byte
    }))
  }

  #[inline]
  pub fn hop_limit(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::HOP_LIMIT)
  }

  #[inline]
  pub fn src_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::SRC_ADDR);
        part
      });
      bytes
    }))
  }

  #[inline]
  pub fn dst_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::DST_ADDR);
        part
      });
      bytes
    }))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion6Packet<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(header_len) = self.header_len();
    let Ok(total_len) = self.total_len();
    let range = header_len..total_len;

    crate::slice_storage::region(data, range)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_version(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, 0);
          byte
        } & 0x0f)
          | u8::wrapping_shl(value & 0x0f, 4_u32);
        let Ok(()) = crate::slice_storage::put(data, 0, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_traffic_class(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, 0);
          byte
        } & 0xf0)
          | u8::wrapping_shr(value & 0xf0, 4_u32);
        let Ok(()) = crate::slice_storage::put(data, 0, octet);
      };

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, 1);
          byte
        } & 0x0f)
          | u8::wrapping_shl(value & 0x0f, 4_u32);
        let Ok(()) = crate::slice_storage::put(data, 1, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_flow_label(
    &mut self,
    value: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      let raw = u32::wrapping_shl(
        u32::from(
          {
            let Ok(byte) = crate::slice_storage::byte(data, 1);
            byte
          } & 0xf0,
        ),
        16_u32,
      ) | (value & 0x0fffff);
      let Ok(()) = NetworkEndian::write_u24(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, 1..4);
          part
        },
        raw,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_payload_len(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::LENGTH);
          part
        },
        value,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_next_header(
    &mut self,
    value: InternetProtocol,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<crate::wire::InternetProtocol>>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::NXT_HDR, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_hop_limit(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::HOP_LIMIT, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_src_addr(
    &mut self,
    value: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::SRC_ADDR);
          part
        },
        &value.octets(),
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_dst_addr(
    &mut self,
    value: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::DST_ADDR);
          part
        },
        &value.octets(),
      );
    };

    Ok(())
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let Ok(total_len) = self.total_len();
    let range = header_len..total_len;
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, range)
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion6Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetProtocolVersion6Representation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv6 ({err})")?;
        Ok(())
      }
    }
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for InternetProtocolVersion6Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct InternetProtocolVersion6Representation {
  pub src_addr: InternetProtocolVersion6Address,
  pub dst_addr: InternetProtocolVersion6Address,
  pub next_header: InternetProtocol,
  pub payload_len: u32,
  pub hop_limit: u8,
}

impl InternetProtocolVersion6Representation {
  pub fn parse<T: AsRef<[u8]> + ?Sized>(
    packet: &InternetProtocolVersion6Packet<&T>,
  ) -> Result<InternetProtocolVersion6Representation> {
    packet.check_len()?;

    {
      let match_value = {
        let Ok(version) = packet.version();
        version.cmp(&6)
      };

      match match_value {
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          return Err(Error);
        }
        core::cmp::Ordering::Equal => {}
      }
    }

    let Ok(src_addr) = packet.src_addr();
    let Ok(dst_addr) = packet.dst_addr();
    let Ok(next_header) = packet.next_header();
    let Ok(payload_len) = packet.payload_len();

    Ok(InternetProtocolVersion6Representation {
      src_addr,
      dst_addr,
      next_header,
      payload_len: u32::from(payload_len),
      hop_limit: {
        let Ok(explicit_value) = packet.hop_limit();
        explicit_value
      },
    })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::DST_ADDR.end)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    packet: &mut InternetProtocolVersion6Packet<T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = packet.set_version(6);
      let Ok(()) = packet.set_traffic_class(0);
      let Ok(()) = packet.set_flow_label(0);
      let Ok(payload_len) = console_core_number_conversion::wrapped::<_, u16>(self.payload_len);
      let Ok(()) = packet.set_payload_len(payload_len);
      let Ok(()) = packet.set_hop_limit(self.hop_limit);
      let Ok(()) = packet.set_next_header(self.next_header);
      let Ok(()) = packet.set_src_addr(self.src_addr);
      let Ok(()) = packet.set_dst_addr(self.dst_addr);
    };

    Ok(())
  }
}

impl fmt::Display for InternetProtocolVersion6Representation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(
      f,
      "IPv6 src={} dst={} nxt_hdr={} hop_limit={}",
      self.src_addr, self.dst_addr, self.next_header, self.hop_limit
    )
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for InternetProtocolVersion6Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    let (ip_repr, payload) = match InternetProtocolVersion6Packet::new_checked(buffer) {
      Err(err) => return write!(f, "{indent}({err})"),
      Ok(ip_packet) => match InternetProtocolVersion6Representation::parse(&ip_packet) {
        Err(crate::wire::Error) => return Ok(()),
        Ok(ip_repr) => {
          write!(f, "{indent}{ip_repr}")?;
          let Ok(ip_packet_payload) = ip_packet.payload();

          (ip_repr, ip_packet_payload)
        }
      },
    };

    pretty_print_ip_payload(f, indent, ip_repr, payload)
  }
}

#[cfg(test)]
pub(crate) mod test {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;
  use crate::wire::pretty_print::PrettyPrinter;

  pub(crate) const MOCK_IP_ADDR_1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  pub(crate) const MOCK_IP_ADDR_2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);
  pub(crate) const MOCK_IP_ADDR_3: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 3);
  pub(crate) const MOCK_IP_ADDR_4: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 4);

  const LINK_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  const UNIQUE_LOCAL_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfd00, 0, 0, 201, 1, 1, 1, 1);
  const GLOBAL_UNICAST_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0x2001, 0xdb8, 0x3, 0, 0, 0, 0, 1);

  const TEST_SOL_NODE_MCAST_ADDR: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 1, 0xff01, 101);

  #[test]
  fn test_basic_multicast() {
    assert!(!IPV6_LINK_LOCAL_ALL_ROUTERS.is_unspecified());
    assert!(IPV6_LINK_LOCAL_ALL_ROUTERS.is_multicast());
    let Ok(link_local) = IPV6_LINK_LOCAL_ALL_ROUTERS.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::Other);
    assert!(!IPV6_LINK_LOCAL_ALL_ROUTERS.is_loopback());
    assert!(!IPV6_LINK_LOCAL_ALL_ROUTERS.is_unique_local());
    let Ok(global_unicast) = IPV6_LINK_LOCAL_ALL_ROUTERS.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited) = IPV6_LINK_LOCAL_ALL_ROUTERS.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Other);
    assert!(!IPV6_LINK_LOCAL_ALL_NODES.is_unspecified());
    assert!(IPV6_LINK_LOCAL_ALL_NODES.is_multicast());
    let Ok(link_local_2) = IPV6_LINK_LOCAL_ALL_NODES.is_link_local();
    assert_eq!(link_local_2, crate::explicit_answers::LinkLocal::Other);
    assert!(!IPV6_LINK_LOCAL_ALL_NODES.is_loopback());
    assert!(!IPV6_LINK_LOCAL_ALL_NODES.is_unique_local());
    let Ok(global_unicast_2) = IPV6_LINK_LOCAL_ALL_NODES.is_global_unicast();
    assert_eq!(
      global_unicast_2,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited_2) = IPV6_LINK_LOCAL_ALL_NODES.is_solicited_node_multicast();
    assert_eq!(solicited_2, crate::explicit_answers::SolicitedNode::Other);
  }

  #[test]
  fn test_basic_link_local() {
    assert!(!LINK_LOCAL_ADDR.is_unspecified());
    assert!(!LINK_LOCAL_ADDR.is_multicast());
    let Ok(link_local) = LINK_LOCAL_ADDR.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::LinkLocal);
    assert!(!LINK_LOCAL_ADDR.is_loopback());
    assert!(!LINK_LOCAL_ADDR.is_unique_local());
    let Ok(global_unicast) = LINK_LOCAL_ADDR.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited) = LINK_LOCAL_ADDR.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Other);
  }

  #[test]
  fn test_basic_loopback() {
    assert!(!InternetProtocolVersion6Address::LOCALHOST.is_unspecified());
    assert!(!InternetProtocolVersion6Address::LOCALHOST.is_multicast());
    let Ok(link_local) = InternetProtocolVersion6Address::LOCALHOST.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::Other);
    assert!(InternetProtocolVersion6Address::LOCALHOST.is_loopback());
    assert!(!InternetProtocolVersion6Address::LOCALHOST.is_unique_local());
    let Ok(global_unicast) = InternetProtocolVersion6Address::LOCALHOST.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited) = InternetProtocolVersion6Address::LOCALHOST.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Other);
  }

  #[test]
  fn test_unique_local() {
    assert!(!UNIQUE_LOCAL_ADDR.is_unspecified());
    assert!(!UNIQUE_LOCAL_ADDR.is_multicast());
    let Ok(link_local) = UNIQUE_LOCAL_ADDR.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::Other);
    assert!(!UNIQUE_LOCAL_ADDR.is_loopback());
    assert!(UNIQUE_LOCAL_ADDR.is_unique_local());
    let Ok(global_unicast) = UNIQUE_LOCAL_ADDR.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited) = UNIQUE_LOCAL_ADDR.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Other);
  }

  #[test]
  fn test_global_unicast() {
    assert!(!GLOBAL_UNICAST_ADDR.is_unspecified());
    assert!(!GLOBAL_UNICAST_ADDR.is_multicast());
    let Ok(link_local) = GLOBAL_UNICAST_ADDR.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::Other);
    assert!(!GLOBAL_UNICAST_ADDR.is_loopback());
    assert!(!GLOBAL_UNICAST_ADDR.is_unique_local());
    let Ok(global_unicast) = GLOBAL_UNICAST_ADDR.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Global
    );
    let Ok(solicited) = GLOBAL_UNICAST_ADDR.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Other);
  }

  #[test]
  fn test_sollicited_node_multicast() {
    assert!(!TEST_SOL_NODE_MCAST_ADDR.is_unspecified());
    assert!(TEST_SOL_NODE_MCAST_ADDR.is_multicast());
    let Ok(link_local) = TEST_SOL_NODE_MCAST_ADDR.is_link_local();
    assert_eq!(link_local, crate::explicit_answers::LinkLocal::Other);
    assert!(!TEST_SOL_NODE_MCAST_ADDR.is_loopback());
    assert!(!TEST_SOL_NODE_MCAST_ADDR.is_unique_local());
    let Ok(global_unicast) = TEST_SOL_NODE_MCAST_ADDR.is_global_unicast();
    assert_eq!(
      global_unicast,
      crate::explicit_answers::GlobalUnicast::Other
    );
    let Ok(solicited) = TEST_SOL_NODE_MCAST_ADDR.is_solicited_node_multicast();
    assert_eq!(solicited, crate::explicit_answers::SolicitedNode::Solicited);
  }

  #[test]
  fn test_mask() {
    let addr = InternetProtocolVersion6Address::new(0x0123, 0x4567, 0x89ab, 0, 0, 0, 0, 1);
    assert_eq!(
      addr.mask(11),
      [0x01, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
      addr.mask(15),
      [0x01, 0x22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
      addr.mask(26),
      [0x01, 0x23, 0x45, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
      addr.mask(128),
      [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1
      ]
    );
    assert_eq!(
      addr.mask(127),
      [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
      ]
    );
  }

  #[test]
  fn test_cidr_addresses() {
    let Ok(cidr) = InternetProtocolVersion6Subnet::new(LINK_LOCAL_ADDR, 56);

    let inside_subnet = [
      [
        0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x02,
      ],
      [
        0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
        0x88,
      ],
      [
        0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
      ],
      [
        0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0xff,
      ],
    ];

    let outside_subnet = [
      [
        0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01,
      ],
      [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01,
      ],
      [
        0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01,
      ],
      [
        0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x02,
      ],
    ];

    for addr in inside_subnet
      .iter()
      .map(|a| InternetProtocolVersion6Address::from_octets(*a))
    {
      let Ok(contains_addr) = cidr.contains_addr(&addr);
      assert!(matches!(
        contains_addr,
        crate::explicit_answers::Membership::Contained
      ));
    }

    for addr in outside_subnet
      .iter()
      .map(|a| InternetProtocolVersion6Address::from_octets(*a))
    {
      let Ok(contains_addr) = cidr.contains_addr(&addr);
      assert!(!matches!(
        contains_addr,
        crate::explicit_answers::Membership::Contained
      ));
    }
  }

  #[test]
  fn test_cidr_subnets() {
    let Ok(cidr) = InternetProtocolVersion6Subnet::new(LINK_LOCAL_ADDR, 56);

    let subnets = [
      (
        [
          0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
          0xff, 0xff,
        ],
        65,
      ),
      (
        [
          0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
          0x00, 0x01,
        ],
        128,
      ),
      (
        [
          0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x12, 0x34,
          0x56, 0x78,
        ],
        96,
      ),
    ];

    let outside =
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0x0101, 0xffff, 0xffff, 0xffff, 0xffff)
        .octets();
    let not_subnets = [
      (outside, 55),
      (outside, 56),
      (outside, 57),
      (InternetProtocolVersion6Address::LOCALHOST.octets(), 128),
    ];

    for (cases, expected) in [
      (
        subnets.as_slice(),
        crate::explicit_answers::Membership::Contained,
      ),
      (
        not_subnets.as_slice(),
        crate::explicit_answers::Membership::Outside,
      ),
    ] {
      for &(octets, prefix) in cases {
        let address = InternetProtocolVersion6Address::from_octets(octets);
        let Ok(subnet) = InternetProtocolVersion6Subnet::new(address, prefix);
        assert_eq!(cidr.contains_subnet(&subnet), Ok(expected));
      }
    }

    let Ok(cidr_without_prefix) = InternetProtocolVersion6Subnet::new(LINK_LOCAL_ADDR, 0);
    let Ok(contains_addr) =
      cidr_without_prefix.contains_addr(&InternetProtocolVersion6Address::LOCALHOST);
    assert!(matches!(
      contains_addr,
      crate::explicit_answers::Membership::Contained
    ));
  }

  #[test]
  fn test_from_eui_64() {
    use crate::wire::EthernetAddress;
    let Ok(ethernet_address) = EthernetAddress::from_bytes(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
    let tests: std::vec::Vec<(HardwareAddress, InternetProtocolVersion6Address)> = vec![(
      HardwareAddress::Ethernet(ethernet_address),
      InternetProtocolVersion6Address::new(
        0x2001, 0xdb8, 0x3, 0x0, 0xa8bb, 0xccff, 0xfedd, 0xeeff,
      ),
    )];

    let Ok(prefix) = InternetProtocolVersion6Subnet::new(
      Into::<core::net::Ipv6Addr>::into(GLOBAL_UNICAST_ADDR.mask(64)),
      64,
    );
    let Ok(wrong_prefix) = InternetProtocolVersion6Subnet::new(
      Into::<core::net::Ipv6Addr>::into(GLOBAL_UNICAST_ADDR.mask(72)),
      72,
    );

    for (hardware, result) in tests {
      assert_eq!(
        InternetProtocolVersion6Address::from_link_prefix(&prefix, hardware),
        Some(result)
      );
      let generated = result;
      let Ok(contains_addr) = prefix.contains_addr(&generated);
      assert!(matches!(
        contains_addr,
        crate::explicit_answers::Membership::Contained
      ));
      assert_eq!(generated, result);
      assert!(
        InternetProtocolVersion6Address::from_link_prefix(&wrong_prefix, hardware).is_none()
      );

      let Ok(cidr) = InternetProtocolVersion6Subnet::from_link_prefix(&prefix, hardware);
      let Ok(generated_2) = InternetProtocolVersion6Subnet::new(result, 64);
      assert_eq!(cidr, Some(generated_2));
      let Ok(contains_subnet) = prefix.contains_subnet(&generated_2);
      assert!(matches!(
        contains_subnet,
        crate::explicit_answers::Membership::Contained
      ));
      let Ok(address) = generated_2.address();
      assert_eq!(address, result);
      assert!(
        {
          let Ok(explicit_value) =
            InternetProtocolVersion6Subnet::from_link_prefix(&wrong_prefix, hardware);
          explicit_value
        }
        .is_none()
      );
    }
  }

  #[test]
  fn test_scope() {
    use super::*;
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff01, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::InterfaceLocal
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff02, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::LinkLocal
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff03, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::Unknown
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff04, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::AdminLocal
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff05, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::SiteLocal
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff08, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::OrganizationLocal
    );
    assert_eq!(
      InternetProtocolVersion6Address::new(0xff0e, 0, 0, 0, 0, 0, 0, 1).x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::Global
    );

    assert_eq!(
      IPV6_LINK_LOCAL_ALL_NODES.x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::LinkLocal
    );

    assert_eq!(
      LINK_LOCAL_ADDR.x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::LinkLocal
    );
    assert_eq!(
      GLOBAL_UNICAST_ADDR.x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::Global
    );
    assert_eq!(
      UNIQUE_LOCAL_ADDR.x_multicast_scope(),
      InternetProtocolVersion6MulticastScope::Global
    );
  }

  static REPR_PACKET_BYTES: [u8; 52] = [
    0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
    0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff, 0xff,
  ];
  static REPR_PAYLOAD_BYTES: [u8; 12] = [
    0x00, 0x01, 0x00, 0x02, 0x00, 0x0c, 0x02, 0x4e, 0xff, 0xff, 0xff, 0xff,
  ];
  const fn packet_repr()
  -> core::result::Result<InternetProtocolVersion6Representation, console_core_never::Never> {
    Ok(InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
      dst_addr: IPV6_LINK_LOCAL_ALL_NODES,
      next_header: InternetProtocol::UserDatagramProtocol,
      payload_len: 12,
      hop_limit: 64,
    })
  }

  #[test]
  fn test_packet_deconstruction() {
    let Ok(packet) = InternetProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES),
    );
    assert_eq!(packet.check_len(), Ok(()));
    let Ok(version) = packet.version();
    assert_eq!(version, 6);
    let Ok(traffic_class) = packet.traffic_class();
    assert_eq!(traffic_class, 0);
    let Ok(flow_label) = packet.flow_label();
    assert_eq!(flow_label, 0);
    let Ok(total_len) = packet.total_len();
    assert_eq!(total_len, 0x34);
    let Ok(payload_len) = packet.payload_len();
    assert_eq!(u32::from(payload_len), {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(REPR_PAYLOAD_BYTES.len());
      length
    });
    let Ok(header) = packet.next_header();
    assert_eq!(header, InternetProtocol::UserDatagramProtocol);
    let Ok(hop_limit) = packet.hop_limit();
    assert_eq!(hop_limit, 0x40);
    let Ok(src_addr) = packet.src_addr();
    assert_eq!(
      src_addr,
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)
    );
    let Ok(dst_addr) = packet.dst_addr();
    assert_eq!(dst_addr, IPV6_LINK_LOCAL_ALL_NODES);
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PAYLOAD_BYTES)
    );
  }

  #[test]
  fn test_packet_construction() {
    let mut bytes = [0xff; 52];
    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });

    let Ok(()) = packet.set_version(6);
    let Ok(version) = packet.version();
    assert_eq!(version, 6);
    let Ok(()) = packet.set_traffic_class(0x99);
    let Ok(packet_version) = packet.version();
    assert_eq!(packet_version, 6);
    let Ok(traffic_class) = packet.traffic_class();
    assert_eq!(traffic_class, 0x99);
    let Ok(()) = packet.set_flow_label(0x54321);
    let Ok(packet_traffic_class) = packet.traffic_class();
    assert_eq!(packet_traffic_class, 0x99);
    let Ok(flow_label) = packet.flow_label();
    assert_eq!(flow_label, 0x54321);
    let Ok(()) = packet.set_payload_len(0xc);
    let Ok(()) = packet.set_next_header(InternetProtocol::UserDatagramProtocol);
    let Ok(()) = packet.set_hop_limit(0xfe);
    let Ok(()) = packet.set_src_addr(IPV6_LINK_LOCAL_ALL_ROUTERS);
    let Ok(()) = packet.set_dst_addr(IPV6_LINK_LOCAL_ALL_NODES);
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PAYLOAD_BYTES),
    );
    let mut expected_bytes = [
      0x69, 0x95, 0x43, 0x21, 0x00, 0x0c, 0x11, 0xfe, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0x02, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let start = u32::wrapping_sub(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(expected_bytes.len());
        length
      },
      {
        let Ok(length) =
          console_core_number_conversion::fitted::<_, u32>(REPR_PAYLOAD_BYTES.len());
        length
      },
    );
    let Ok(()) = crate::slice_storage::copy(
      {
        let Ok(part) = crate::slice_storage::region_mut(&mut expected_bytes, start..);
        part
      },
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PAYLOAD_BYTES),
    );
    assert_eq!(packet.check_len(), Ok(()));
    let Ok(inner) = packet.into_inner();
    assert_eq!(&*inner, expected_bytes.as_slice());
  }

  #[test]
  fn test_overlong() {
    let mut bytes = vec![];
    bytes.extend(::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES));
    bytes.push(0);

    let Ok(packet) = InternetProtocolVersion6Packet::new_unchecked(&bytes);
    let Ok(payload) = packet.payload();
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
        length
      },
      {
        let Ok(length) =
          console_core_number_conversion::fitted::<_, u32>(REPR_PAYLOAD_BYTES.len());
        length
      }
    );
    let Ok(mut packet_mut) = InternetProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(payload_mut) = packet_mut.payload_mut();
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_mut.len());
        length
      },
      {
        let Ok(length) =
          console_core_number_conversion::fitted::<_, u32>(REPR_PAYLOAD_BYTES.len());
        length
      }
    );
  }

  #[test]
  fn test_total_len_overflow() {
    let mut bytes = vec![];
    bytes.extend(::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES));
    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_payload_len(0x80);

    assert_eq!(
      InternetProtocolVersion6Packet::new_checked(&bytes).unwrap_err(),
      Error
    );
  }

  #[test]
  fn test_repr_parse_valid() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES),
    );
    let repr = InternetProtocolVersion6Representation::parse(&packet)?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_repr_parse_bad_version() {
    let mut bytes = [0; 40];
    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = packet.set_version(4);
    let Ok(()) = packet.set_payload_len(0);
    let Ok(inner) = packet.into_inner();
    let Ok(packet_2) = InternetProtocolVersion6Packet::new_unchecked(&*inner);
    assert_eq!(
      InternetProtocolVersion6Representation::parse(&packet_2),
      Err(Error)
    );
  }

  #[test]
  fn test_repr_parse_smaller_than_header() {
    let mut bytes = [0; 40];
    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = packet.set_version(6);
    let Ok(()) = packet.set_payload_len(39);
    let Ok(inner) = packet.into_inner();
    let Ok(packet_2) = InternetProtocolVersion6Packet::new_unchecked(&*inner);
    assert_eq!(
      InternetProtocolVersion6Representation::parse(&packet_2),
      Err(Error)
    );
  }

  #[test]
  fn test_repr_parse_smaller_than_payload() {
    let mut bytes = [0; 40];
    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = packet.set_version(6);
    let Ok(()) = packet.set_payload_len(1);
    let Ok(inner) = packet.into_inner();
    let Ok(packet_2) = InternetProtocolVersion6Packet::new_unchecked(&*inner);
    assert_eq!(
      InternetProtocolVersion6Representation::parse(&packet_2),
      Err(Error)
    );
  }

  #[test]
  fn test_basic_repr_emit() {
    let Ok(repr) = packet_repr();

    let mut bytes = vec![
      0xff;
      {
        let Ok(native) = console_core_number_conversion::index(
          {
            let Ok(explicit_value) = repr.buffer_len();
            explicit_value
          }
          .within_limits_add({
            let Ok(size) =
              console_core_number_conversion::fitted::<_, u32>(REPR_PAYLOAD_BYTES.len());
            size
          }),
        );
        native
      }
      .min(65535)
    ];

    let Ok(mut packet) = InternetProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut packet);
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(payload_mut, &REPR_PAYLOAD_BYTES);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES)
    );
  }

  #[test]
  fn test_pretty_print() {
    let packet_bytes = ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES);
    let Ok(pretty_printer) =
      PrettyPrinter::<InternetProtocolVersion6Packet<&'static [u8]>>::new("\n", &packet_bytes);
    assert_eq!(
      format!("{}", pretty_printer),
      "\nIPv6 src=fe80::1 dst=ff02::1 nxt_hdr=UDP hop_limit=64\n \\ UDP src=1 dst=2 len=4"
    );
  }
}
