use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::{checksum, pretty_print_ip_payload};

use super::InternetProtocol;

pub const IPV4_MIN_MTU: u32 = 576;

pub const IPV4_MULTICAST_ALL_SYSTEMS: InternetProtocolVersion4Address =
  InternetProtocolVersion4Address::new(224, 0, 0, 1);

pub const IPV4_MULTICAST_ALL_ROUTERS: InternetProtocolVersion4Address =
  InternetProtocolVersion4Address::new(224, 0, 0, 2);

const MINIMUM_IHL_BYTES: u8 = 20;

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd, Clone, Copy)]
pub struct InternetProtocolVersion4FragKey {
  id: u16,
  src_addr: InternetProtocolVersion4Address,
  dst_addr: InternetProtocolVersion4Address,
  protocol: InternetProtocol,
}

pub type InternetProtocolVersion4Address = core::net::Ipv4Addr;

pub(crate) trait InternetProtocolVersion4AddressExt {
  fn x_is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never>;

  fn prefix_len(&self) -> Option<u8>;
}

impl InternetProtocolVersion4AddressExt for InternetProtocolVersion4Address {
  fn x_is_unicast(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Unicast, console_core_never::Never> {
    Ok(crate::explicit_answers::Unicast::from(
      !(self.is_broadcast() || self.is_multicast() || self.is_unspecified()),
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
pub struct InternetProtocolVersion4Subnet {
  address: InternetProtocolVersion4Address,
  prefix_len: u8,
}

impl InternetProtocolVersion4Subnet {
  #[doc = "Construct a subnet, limiting the prefix to the 32 available address bits."]
  pub const fn new(
    address: InternetProtocolVersion4Address,
    requested_prefix: u8,
  ) -> core::result::Result<InternetProtocolVersion4Subnet, console_core_never::Never> {
    let prefix_len = match requested_prefix {
      0..=32 => requested_prefix,
      33.. => 32,
    };

    Ok(InternetProtocolVersion4Subnet {
      address,
      prefix_len,
    })
  }

  pub fn from_netmask(
    addr: InternetProtocolVersion4Address,
    netmask: InternetProtocolVersion4Address,
  ) -> Result<InternetProtocolVersion4Subnet> {
    let netmask_2 = netmask.to_bits();

    match crate::explicit_answers::Flag::from(
      netmask_2.leading_zeros() == 0 && netmask_2.trailing_zeros() == netmask_2.count_zeros(),
    ) {
      crate::explicit_answers::Flag::Set => Ok(InternetProtocolVersion4Subnet {
        address: addr,
        prefix_len: match console_core_number_conversion::wrapped::<_, u8>(netmask_2.count_ones())
        {
          Ok(converted_position) => converted_position,
        },
      }),
      crate::explicit_answers::Flag::Clear => Err(Error),
    }
  }

  pub const fn address(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4Address, console_core_never::Never> {
    Ok(self.address)
  }

  pub const fn prefix_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    Ok(self.prefix_len)
  }

  pub const fn netmask(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4Address, console_core_never::Never> {
    match self.prefix_len {
      0 => {
        return Ok(InternetProtocolVersion4Address::new(0, 0, 0, 0));
      }
      _ => {}
    }

    let number = 0xffffffffu32 << (32 - self.prefix_len);

    Ok(InternetProtocolVersion4Address::from_bits(number))
  }

  pub fn broadcast(
    &self,
  ) -> core::result::Result<Option<InternetProtocolVersion4Address>, console_core_never::Never>
  {
    let Ok(network) = self.network();

    match crate::explicit_answers::Flag::from(
      network.prefix_len == 31 || network.prefix_len == 32,
    ) {
      crate::explicit_answers::Flag::Set => {
        return Ok(None);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let network_number = network.address.to_bits();
    let number = network_number | u32::wrapping_shr(0xffffffffu32, u32::from(network.prefix_len));

    Ok(Some(InternetProtocolVersion4Address::from_bits(number)))
  }

  pub const fn network(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4Subnet, console_core_never::Never> {
    Ok(InternetProtocolVersion4Subnet {
      address: InternetProtocolVersion4Address::from_bits(
        self.address.to_bits() & {
          let Ok(explicit_value) = self.netmask();
          explicit_value
        }
        .to_bits(),
      ),
      prefix_len: self.prefix_len,
    })
  }

  pub fn contains_addr(
    &self,
    addr: &InternetProtocolVersion4Address,
  ) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
    Ok(crate::explicit_answers::Membership::from(
      self.address.to_bits() & {
        let Ok(explicit_value) = self.netmask();
        explicit_value
      }
      .to_bits()
        == addr.to_bits() & {
          let Ok(explicit_value) = self.netmask();
          explicit_value
        }
        .to_bits(),
    ))
  }

  pub fn contains_subnet(
    &self,
    subnet: &InternetProtocolVersion4Subnet,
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

impl fmt::Display for InternetProtocolVersion4Subnet {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{}/{}", self.address, self.prefix_len)
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InternetProtocolVersion4Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const VER_IHL: u32 = 0;
  pub const DSCP_ECN: u32 = 1;
  pub const LENGTH: Field = 2..4;
  pub const IDENT: Field = 4..6;
  pub const FLG_OFF: Field = 6..8;
  pub const TTL: u32 = 8;
  pub const PROTOCOL: u32 = 9;
  pub const CHECKSUM: Field = 10..12;
  pub const SRC_ADDR: Field = 12..16;
  pub const DST_ADDR: Field = 16..20;
}

pub const IPV4_HEADER_LEN: u32 = field::DST_ADDR.end;

impl<T: AsRef<[u8]>> InternetProtocolVersion4Packet<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetProtocolVersion4Packet<T>, console_core_never::Never> {
    Ok(InternetProtocolVersion4Packet { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion4Packet<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  pub fn check_len(&self) -> Result<()> {
    let Ok(length) = console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());

    match length.cmp(&field::DST_ADDR.end) {
      core::cmp::Ordering::Less => return Err(Error),
      core::cmp::Ordering::Greater | core::cmp::Ordering::Equal => {}
    }

    let Ok(header) = self.header_len();
    let Ok(total) = self.total_len();

    match crate::explicit_answers::Flag::from(
      header >= MINIMUM_IHL_BYTES && u16::from(header) <= total && u32::from(total) <= length,
    ) {
      crate::explicit_answers::Flag::Set => Ok(()),
      crate::explicit_answers::Flag::Clear => Err(Error),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn version(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::VER_IHL);
        byte
      },
      4_u32,
    ))
  }

  #[inline]
  pub fn header_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_mul(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::VER_IHL);
        byte
      } & 0x0f,
      4,
    ))
  }

  pub fn dscp(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::DSCP_ECN);
        byte
      },
      2_u32,
    ))
  }

  pub fn ecn(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::DSCP_ECN);
        byte
      } & 0x03,
    )
  }

  #[inline]
  pub fn total_len(&self) -> core::result::Result<u16, console_core_never::Never> {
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
  pub fn ident(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::IDENT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn dont_frag(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Fragmentation, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(crate::explicit_answers::Fragmentation::from(
      {
        let Ok(explicit_value) = NetworkEndian::read_u16({
          let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
          part
        });
        explicit_value
      } & 0x4000
        != 0,
    ))
  }

  #[inline]
  pub fn more_frags(
    &self,
  ) -> core::result::Result<crate::explicit_answers::MoreFragments, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(crate::explicit_answers::MoreFragments::from(
      {
        let Ok(explicit_value) = NetworkEndian::read_u16({
          let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
          part
        });
        explicit_value
      } & 0x2000
        != 0,
    ))
  }

  #[inline]
  pub fn frag_offset(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u16::wrapping_shl(
      {
        let Ok(explicit_value) = NetworkEndian::read_u16({
          let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
          part
        });
        explicit_value
      },
      3_u32,
    ))
  }

  #[inline]
  pub fn hop_limit(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::TTL)
  }

  #[inline]
  pub fn next_header(&self) -> core::result::Result<InternetProtocol, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocol::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::PROTOCOL);
      byte
    }))
  }

  #[inline]
  pub fn checksum(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::CHECKSUM);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn src_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion4Address::from_octets({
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
  ) -> core::result::Result<InternetProtocolVersion4Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion4Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::DST_ADDR);
        part
      });
      bytes
    }))
  }

  pub fn verify_checksum(
    &self,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    let data = self.buffer.as_ref();
    let Ok(header_len) = self.header_len();

    Ok(crate::explicit_answers::ChecksumValidity::from(
      {
        let Ok(explicit_value) = checksum::data({
          let Ok(part) = crate::slice_storage::region(data, ..u32::from(header_len));
          part
        });
        explicit_value
      } == !0,
    ))
  }

  pub fn get_key(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4FragKey, console_core_never::Never> {
    let Ok(id) = self.ident();
    let Ok(src_addr) = self.src_addr();
    let Ok(dst_addr) = self.dst_addr();
    let Ok(protocol) = self.next_header();

    Ok(InternetProtocolVersion4FragKey {
      id,
      src_addr,
      dst_addr,
      protocol,
    })
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion4Packet<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let range = u32::from(header_len)..u32::from({
      let Ok(explicit_value) = self.total_len();
      explicit_value
    });
    let data = self.buffer.as_ref();

    crate::slice_storage::region(data, range)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion4Packet<T> {
  #[inline]
  pub fn set_version(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, field::VER_IHL);
          byte
        } & !0xf0)
          | u8::wrapping_shl(value, 4_u32);
        let Ok(()) = crate::slice_storage::put(data, field::VER_IHL, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_header_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, field::VER_IHL);
          byte
        } & !0x0f)
          | (u8::wrapping_div(value, 4) & 0x0f);
        let Ok(()) = crate::slice_storage::put(data, field::VER_IHL, octet);
      };
    };

    Ok(())
  }

  pub fn set_dscp(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, field::DSCP_ECN);
          byte
        } & !0xfc)
          | u8::wrapping_shl(value, 2_u32);
        let Ok(()) = crate::slice_storage::put(data, field::DSCP_ECN, octet);
      }
    };

    Ok(())
  }

  pub fn set_ecn(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = ({
          let Ok(byte) = crate::slice_storage::byte(data, field::DSCP_ECN);
          byte
        } & !0x03)
          | (value & 0x03);
        let Ok(()) = crate::slice_storage::put(data, field::DSCP_ECN, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_total_len(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::LENGTH);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_ident(&mut self, value: u16) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::IDENT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn clear_flags(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
        part
      });
      let raw_2 = raw & !0xe000;
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLG_OFF);
          part
        },
        raw_2,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_dont_frag(
    &mut self,
    value: crate::explicit_answers::Fragmentation,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::Fragmentation::Prohibited => raw | 0x4000,
        crate::explicit_answers::Fragmentation::Allowed => raw & !0x4000,
      };
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLG_OFF);
          part
        },
        raw_2,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_more_frags(
    &mut self,
    value: crate::explicit_answers::MoreFragments,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
        part
      });
      let raw_2 = match value {
        crate::explicit_answers::MoreFragments::More => raw | 0x2000,
        crate::explicit_answers::MoreFragments::Last => raw & !0x2000,
      };
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLG_OFF);
          part
        },
        raw_2,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_frag_offset(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(raw) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::FLG_OFF);
        part
      });
      let raw_2 = (raw & 0xe000) | u16::wrapping_shr(value, 3_u32);
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FLG_OFF);
          part
        },
        raw_2,
      );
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
        let Ok(()) = crate::slice_storage::put(data, field::TTL, octet);
      }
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
        let Ok(()) = crate::slice_storage::put(data, field::PROTOCOL, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_checksum(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::CHECKSUM);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_src_addr(
    &mut self,
    value: InternetProtocolVersion4Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, field::SRC_ADDR);
            part
          },
          &value.octets(),
        );
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_dst_addr(
    &mut self,
    value: InternetProtocolVersion4Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, field::DST_ADDR);
            part
          },
          &value.octets(),
        );
      }
    };

    Ok(())
  }

  pub fn fill_checksum(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_checksum(0);
      let checksum = {
        let data = self.buffer.as_ref();
        let Ok(header_len) = self.header_len();

        !{
          let Ok(explicit_value) = checksum::data({
            let Ok(part) = crate::slice_storage::region(data, ..u32::from(header_len));
            part
          });
          explicit_value
        }
      };
      let Ok(set_checksum) = self.set_checksum(checksum);

      set_checksum
    };

    Ok(())
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let range = u32::from(header_len)..u32::from({
      let Ok(explicit_value) = self.total_len();
      explicit_value
    });
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, range)
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for InternetProtocolVersion4Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct InternetProtocolVersion4Representation {
  pub src_addr: InternetProtocolVersion4Address,
  pub dst_addr: InternetProtocolVersion4Address,
  pub next_header: InternetProtocol,
  pub payload_len: u32,
  pub hop_limit: u8,
}

impl InternetProtocolVersion4Representation {
  pub fn parse<T: AsRef<[u8]> + ?Sized>(
    packet: &InternetProtocolVersion4Packet<&T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<InternetProtocolVersion4Representation> {
    packet.check_len()?;

    {
      let match_value = {
        let Ok(version) = packet.version();
        version.cmp(&4)
      };

      match match_value {
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
          return Err(Error);
        }
        core::cmp::Ordering::Equal => {}
      }
    }

    {
      let match_value = {
        let Ok(rx) = checksum_caps.internet_protocol_version_4.rx();

        crate::explicit_answers::Flag::from(
          matches!(rx, crate::explicit_answers::ChecksumComputation::Computed)
            && !matches!(
              {
                let Ok(explicit_value) = packet.verify_checksum();
                explicit_value
              },
              crate::explicit_answers::ChecksumValidity::Valid
            ),
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Err(Error);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    {
      let match_value = {
        let Ok(more_frags) = packet.more_frags();

        crate::explicit_answers::Flag::from(
          matches!(more_frags, crate::explicit_answers::MoreFragments::More) || {
            let Ok(explicit_value) = packet.frag_offset();
            explicit_value
          } != 0,
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Err(Error);
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(total_len) = packet.total_len();
    let payload_len = u32::wrapping_sub(
      u32::from(total_len),
      u32::from({
        let Ok(explicit_value) = packet.header_len();
        explicit_value
      }),
    );

    let Ok(src_addr) = packet.src_addr();
    let Ok(dst_addr) = packet.dst_addr();
    let Ok(next_header) = packet.next_header();
    let Ok(hop_limit) = packet.hop_limit();

    Ok(InternetProtocolVersion4Representation {
      src_addr,
      dst_addr,
      next_header,
      payload_len,
      hop_limit,
    })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::DST_ADDR.end)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]>>(
    &self,
    packet: &mut InternetProtocolVersion4Packet<T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = packet.set_version(4);
      let Ok(()) = packet.set_header_len(
        match console_core_number_conversion::wrapped::<_, u8>(field::DST_ADDR.end) {
          Ok(converted_position) => converted_position,
        },
      );
      let Ok(()) = packet.set_dscp(0);
      let Ok(()) = packet.set_ecn(0);
      let Ok(header_len) = packet.header_len();
      let total_len = u16::wrapping_add(
        u16::from(header_len),
        match console_core_number_conversion::wrapped::<_, u16>(self.payload_len) {
          Ok(converted_position) => converted_position,
        },
      );
      let Ok(()) = packet.set_total_len(total_len);
      let Ok(()) = packet.set_ident(0);
      let Ok(()) = packet.clear_flags();
      let Ok(()) = packet.set_more_frags(crate::explicit_answers::MoreFragments::Last);
      let Ok(()) = packet.set_dont_frag(crate::explicit_answers::Fragmentation::Prohibited);
      let Ok(()) = packet.set_frag_offset(0);
      let Ok(()) = packet.set_hop_limit(self.hop_limit);
      let Ok(()) = packet.set_next_header(self.next_header);
      let Ok(()) = packet.set_src_addr(self.src_addr);
      let Ok(()) = packet.set_dst_addr(self.dst_addr);

      {
        let Ok(tx) = checksum_caps.internet_protocol_version_4.tx();

        match tx {
          crate::explicit_answers::ChecksumComputation::Computed => {
            let Ok(()) = packet.fill_checksum();
          }
          crate::explicit_answers::ChecksumComputation::Skipped => {
            let Ok(()) = packet.set_checksum(0);
          }
        }
      }
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion4Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(ignored) = ChecksumCapabilities::ignored();

    match InternetProtocolVersion4Representation::parse(self, &ignored) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv4 ({err})")?;
        let Ok(src_addr) = self.src_addr();
        let Ok(dst_addr) = self.dst_addr();
        let Ok(header) = self.next_header();
        let Ok(hop_limit) = self.hop_limit();
        write!(
          f,
          " src={} dst={} proto={} hop_limit={}",
          src_addr, dst_addr, header, hop_limit
        )?;

        {
          let match_value = {
            let Ok(version) = self.version();
            version.cmp(&4)
          };

          match match_value {
            core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
              let Ok(version) = self.version();
              write!(f, " ver={}", version)?;
            }
            core::cmp::Ordering::Equal => {}
          }
        }

        {
          let match_value = {
            let Ok(header_len) = self.header_len();
            header_len.cmp(&20)
          };

          match match_value {
            core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
              let Ok(header_len) = self.header_len();
              write!(f, " hlen={}", header_len)?;
            }
            core::cmp::Ordering::Equal => {}
          }
        }

        {
          let Ok(dscp) = self.dscp();

          match dscp {
            1.. => {
              let Ok(dscp_2) = self.dscp();
              write!(f, " dscp={}", dscp_2)?;
            }
            0 => {}
          }
        }

        {
          let Ok(ecn) = self.ecn();

          match ecn {
            1.. => {
              let Ok(ecn_2) = self.ecn();
              write!(f, " ecn={}", ecn_2)?;
            }
            0 => {}
          }
        }

        let Ok(total_len) = self.total_len();
        write!(f, " tlen={}", total_len)?;

        {
          let Ok(dont_frag) = self.dont_frag();

          match dont_frag {
            crate::explicit_answers::Fragmentation::Prohibited => {
              write!(f, " df")?;
            }
            crate::explicit_answers::Fragmentation::Allowed => {}
          }
        }

        {
          let Ok(more_frags) = self.more_frags();

          match more_frags {
            crate::explicit_answers::MoreFragments::More => {
              write!(f, " mf")?;
            }
            crate::explicit_answers::MoreFragments::Last => {}
          }
        }

        {
          let Ok(frag_offset) = self.frag_offset();

          match frag_offset {
            1.. => {
              let Ok(frag_offset_2) = self.frag_offset();
              write!(f, " off={}", frag_offset_2)?;
            }
            0 => {}
          }
        }

        {
          let match_value = {
            let Ok(more_frags) = self.more_frags();

            crate::explicit_answers::Flag::from(
              matches!(more_frags, crate::explicit_answers::MoreFragments::More) || {
                let Ok(explicit_value) = self.frag_offset();
                explicit_value
              } != 0,
            )
          };

          match match_value {
            crate::explicit_answers::Flag::Set => {
              let Ok(ident) = self.ident();
              write!(f, " id={}", ident)?;
            }
            crate::explicit_answers::Flag::Clear => {}
          }
        }

        Ok(())
      }
    }
  }
}

impl fmt::Display for InternetProtocolVersion4Representation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(
      f,
      "IPv4 src={} dst={} proto={}",
      self.src_addr, self.dst_addr, self.next_header
    )
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for InternetProtocolVersion4Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    use crate::wire::internet_protocol::checksum::format_checksum;

    let Ok(checksum_caps) = ChecksumCapabilities::ignored();

    let packet = match InternetProtocolVersion4Packet::new_checked(buffer) {
      Ok(packet) => packet,
      Err(error) => return write!(f, "{indent}({error})"),
    };
    let ip_repr = match InternetProtocolVersion4Representation::parse(&packet, &checksum_caps) {
      Ok(parsed) => parsed,
      Err(crate::wire::Error) => return Ok(()),
    };
    let Ok(more) = packet.more_frags();
    let Ok(offset) = packet.frag_offset();

    match (more, offset) {
      (crate::explicit_answers::MoreFragments::Last, 0) => {}
      (crate::explicit_answers::MoreFragments::More, _) | (_, 1..) => {
        return write!(
          f,
          "{indent}IPv4 Fragment more_frags={} offset={offset}",
          matches!(more, crate::explicit_answers::MoreFragments::More)
        );
      }
    }

    write!(f, "{indent}{ip_repr}")?;
    let Ok(valid) = packet.verify_checksum();
    format_checksum(f, valid, crate::explicit_answers::ChecksumValidity::Invalid)?;
    let Ok(payload) = packet.payload();
    pretty_print_ip_payload(f, indent, ip_repr, payload)
  }
}

#[cfg(test)]
pub(crate) mod test {
  use console_core_arithmetic::WithinLimitsAdd;
  use super::*;

  static PACKET_BYTES: [u8; 30] = [
    0x45, 0x00, 0x00, 0x1e, 0x01, 0x02, 0x62, 0x03, 0x1a, 0x01, 0xd5, 0x6e, 0x11, 0x12, 0x13,
    0x14, 0x21, 0x22, 0x23, 0x24, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
  ];

  static PAYLOAD_BYTES: [u8; 10] = [0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];

  #[test]
  fn test_deconstruct() {
    let Ok(packet) = InternetProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES),
    );
    let Ok(version) = packet.version();
    assert_eq!(version, 4);
    let Ok(header_len) = packet.header_len();
    assert_eq!(header_len, 20);
    let Ok(dscp) = packet.dscp();
    assert_eq!(dscp, 0);
    let Ok(ecn) = packet.ecn();
    assert_eq!(ecn, 0);
    let Ok(total_len) = packet.total_len();
    assert_eq!(total_len, 30);
    let Ok(ident) = packet.ident();
    assert_eq!(ident, 0x102);
    let Ok(more_frags) = packet.more_frags();
    assert!(matches!(
      more_frags,
      crate::explicit_answers::MoreFragments::More
    ));
    let Ok(dont_frag) = packet.dont_frag();
    assert!(matches!(
      dont_frag,
      crate::explicit_answers::Fragmentation::Prohibited
    ));
    let Ok(frag_offset) = packet.frag_offset();
    assert_eq!(frag_offset, u16::wrapping_mul(0x203, 8));
    let Ok(hop_limit) = packet.hop_limit();
    assert_eq!(hop_limit, 0x1a);
    let Ok(header) = packet.next_header();
    assert_eq!(header, InternetProtocol::InternetControlMessageProtocol);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0xd56e);
    let Ok(src_addr) = packet.src_addr();
    assert_eq!(
      src_addr,
      InternetProtocolVersion4Address::new(0x11, 0x12, 0x13, 0x14)
    );
    let Ok(dst_addr) = packet.dst_addr();
    assert_eq!(
      dst_addr,
      InternetProtocolVersion4Address::new(0x21, 0x22, 0x23, 0x24)
    );
    let Ok(verify_checksum) = packet.verify_checksum();
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 30];
    let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_version(4);
    let Ok(()) = packet.set_header_len(20);
    let Ok(()) = packet.clear_flags();
    let Ok(()) = packet.set_dscp(0);
    let Ok(()) = packet.set_ecn(0);
    let Ok(()) = packet.set_total_len(30);
    let Ok(()) = packet.set_ident(0x102);
    let Ok(()) = packet.set_more_frags(crate::explicit_answers::MoreFragments::More);
    let Ok(()) = packet.set_dont_frag(crate::explicit_answers::Fragmentation::Prohibited);
    let Ok(()) = packet.set_frag_offset(u16::wrapping_mul(0x203, 8));
    let Ok(()) = packet.set_hop_limit(0x1a);
    let Ok(()) = packet.set_next_header(InternetProtocol::InternetControlMessageProtocol);
    let Ok(()) =
      packet.set_src_addr(InternetProtocolVersion4Address::new(0x11, 0x12, 0x13, 0x14));
    let Ok(()) =
      packet.set_dst_addr(InternetProtocolVersion4Address::new(0x21, 0x22, 0x23, 0x24));
    let Ok(()) = packet.fill_checksum();
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_overlong() {
    let mut bytes = vec![];
    bytes.extend(::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES));
    bytes.push(0);

    let Ok(packet) = InternetProtocolVersion4Packet::new_unchecked(&bytes);
    let Ok(payload) = packet.payload();
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
        length
      },
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(PAYLOAD_BYTES.len());
        length
      }
    );
    let Ok(mut packet_mut) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(payload_mut) = packet_mut.payload_mut();
    assert_eq!(
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload_mut.len());
        length
      },
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(PAYLOAD_BYTES.len());
        length
      }
    );
  }

  #[test]
  fn test_total_len_overflow() {
    let mut bytes = vec![];
    bytes.extend(::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES));
    let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_total_len(128);

    assert_eq!(
      InternetProtocolVersion4Packet::new_checked(&bytes).unwrap_err(),
      Error
    );
  }

  static REPR_PACKET_BYTES: [u8; 24] = [
    0x45, 0x00, 0x00, 0x18, 0x00, 0x00, 0x40, 0x00, 0x40, 0x01, 0xd2, 0x79, 0x11, 0x12, 0x13,
    0x14, 0x21, 0x22, 0x23, 0x24, 0xaa, 0x00, 0x00, 0xff,
  ];

  static REPR_PAYLOAD_BYTES: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  const fn packet_repr()
  -> core::result::Result<InternetProtocolVersion4Representation, console_core_never::Never> {
    Ok(InternetProtocolVersion4Representation {
      src_addr: InternetProtocolVersion4Address::new(0x11, 0x12, 0x13, 0x14),
      dst_addr: InternetProtocolVersion4Address::new(0x21, 0x22, 0x23, 0x24),
      next_header: InternetProtocol::InternetControlMessageProtocol,
      payload_len: 4,
      hop_limit: 64,
    })
  }

  #[test]
  fn test_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES),
    );
    let repr =
      InternetProtocolVersion4Representation::parse(&packet, &ChecksumCapabilities::default())?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_parse_bad_version() {
    let mut bytes = vec![0; 24];
    let Ok(()) = crate::slice_storage::copy(
      &mut bytes,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES),
    );
    let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_version(6);
    let Ok(()) = packet.fill_checksum();
    let Ok(inner) = packet.into_inner();
    let Ok(packet_2) = InternetProtocolVersion4Packet::new_unchecked(&*inner);
    assert_eq!(
      InternetProtocolVersion4Representation::parse(&packet_2, &ChecksumCapabilities::default()),
      Err(Error)
    );
  }

  #[test]
  fn test_parse_total_len_less_than_header_len() {
    let mut bytes = vec![0; 40];
    let Ok(()) = crate::slice_storage::put(&mut bytes, 0, 0x09);
    assert_eq!(
      InternetProtocolVersion4Packet::new_checked(&mut bytes),
      Err(Error)
    );
  }

  #[test]
  fn test_parse_small_ihl() {
    let mut bytes = vec![0; 24];
    let Ok(()) = crate::slice_storage::copy(
      &mut bytes,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES),
    );
    let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_header_len(16);

    assert_eq!(
      InternetProtocolVersion4Packet::new_checked(&mut bytes),
      Err(Error)
    );
  }

  #[test]
  fn test_emit() {
    let Ok(repr) = packet_repr();

    let mut bytes = vec![
      0xa5;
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

    let Ok(mut packet) = InternetProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut packet, &ChecksumCapabilities::default());
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(payload_mut, &REPR_PAYLOAD_BYTES);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_BYTES)
    );
  }

  #[test]
  fn test_unspecified() {
    assert!(InternetProtocolVersion4Address::UNSPECIFIED.is_unspecified());
    assert!(!InternetProtocolVersion4Address::UNSPECIFIED.is_broadcast());
    assert!(!InternetProtocolVersion4Address::UNSPECIFIED.is_multicast());
    assert!(!InternetProtocolVersion4Address::UNSPECIFIED.is_link_local());
    assert!(!InternetProtocolVersion4Address::UNSPECIFIED.is_loopback());
  }

  #[test]
  fn test_broadcast() {
    assert!(!InternetProtocolVersion4Address::BROADCAST.is_unspecified());
    assert!(InternetProtocolVersion4Address::BROADCAST.is_broadcast());
    assert!(!InternetProtocolVersion4Address::BROADCAST.is_multicast());
    assert!(!InternetProtocolVersion4Address::BROADCAST.is_link_local());
    assert!(!InternetProtocolVersion4Address::BROADCAST.is_loopback());
  }

  #[test]
  fn test_cidr_addresses() {
    let Ok(cidr) = InternetProtocolVersion4Subnet::new(
      InternetProtocolVersion4Address::new(192, 168, 1, 10),
      24,
    );

    let inside_subnet = [
      [192, 168, 1, 0],
      [192, 168, 1, 1],
      [192, 168, 1, 2],
      [192, 168, 1, 10],
      [192, 168, 1, 127],
      [192, 168, 1, 255],
    ];

    let outside_subnet = [
      [192, 168, 0, 0],
      [127, 0, 0, 1],
      [192, 168, 2, 0],
      [192, 168, 0, 255],
      [0, 0, 0, 0],
      [255, 255, 255, 255],
    ];

    for addr in inside_subnet
      .iter()
      .map(|a| InternetProtocolVersion4Address::from_octets(*a))
    {
      let Ok(contains_addr) = cidr.contains_addr(&addr);
      assert!(matches!(
        contains_addr,
        crate::explicit_answers::Membership::Contained
      ));
    }

    for addr in outside_subnet
      .iter()
      .map(|a| InternetProtocolVersion4Address::from_octets(*a))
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
    let Ok(cidr) = InternetProtocolVersion4Subnet::new(
      InternetProtocolVersion4Address::new(192, 168, 1, 10),
      24,
    );

    let subnets = [
      ([192, 168, 1, 0], 32),
      ([192, 168, 1, 255], 24),
      ([192, 168, 1, 10], 30),
    ];

    let not_subnets = [
      ([192, 168, 1, 10], 23),
      ([127, 0, 0, 1], 8),
      ([192, 168, 1, 0], 0),
      ([192, 168, 0, 255], 32),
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
        let address = InternetProtocolVersion4Address::from_octets(octets);
        let Ok(subnet) = InternetProtocolVersion4Subnet::new(address, prefix);
        assert_eq!(cidr.contains_subnet(&subnet), Ok(expected));
      }
    }

    let Ok(address) = cidr.address();
    let Ok(cidr_without_prefix) = InternetProtocolVersion4Subnet::new(address, 0);
    let Ok(contains_addr) =
      cidr_without_prefix.contains_addr(&InternetProtocolVersion4Address::new(127, 0, 0, 1));
    assert!(matches!(
      contains_addr,
      crate::explicit_answers::Membership::Contained
    ));
  }

  #[test]
  fn test_cidr_from_netmask() {
    for octets in [[1, 0, 2, 0], [0; 4]] {
      let mask = InternetProtocolVersion4Address::from_octets(octets);
      assert_eq!(
        InternetProtocolVersion4Subnet::from_netmask(
          InternetProtocolVersion4Address::UNSPECIFIED,
          mask
        ),
        Err(crate::wire::Error)
      );
    }

    for (address, prefix, mask) in [
      ([0, 0, 0, 1], 24, [255, 255, 255, 0]),
      ([192, 168, 0, 1], 16, [255, 255, 0, 0]),
      ([172, 16, 0, 1], 12, [255, 240, 0, 0]),
      ([255, 255, 255, 1], 24, [255, 255, 255, 0]),
      ([255; 4], 32, [255; 4]),
    ] {
      let host = InternetProtocolVersion4Address::from_octets(address);
      let netmask = InternetProtocolVersion4Address::from_octets(mask);
      let Ok(expected) = InternetProtocolVersion4Subnet::new(host, prefix);
      assert_eq!(
        InternetProtocolVersion4Subnet::from_netmask(host, netmask),
        Ok(expected)
      );
    }
  }

  #[test]
  fn test_cidr_netmask() {
    for (address, prefix, mask) in [
      ([0; 4], 0, [0; 4]),
      ([0; 4], 24, [255, 255, 255, 0]),
      ([0; 4], 32, [255; 4]),
      ([127, 0, 0, 0], 8, [255, 0, 0, 0]),
      ([192, 168, 0, 0], 16, [255, 255, 0, 0]),
      ([192, 168, 1, 1], 16, [255, 255, 0, 0]),
      ([192, 168, 1, 1], 17, [255, 255, 128, 0]),
      ([172, 16, 0, 0], 12, [255, 240, 0, 0]),
      ([255, 255, 255, 1], 24, [255, 255, 255, 0]),
      ([255; 4], 32, [255; 4]),
    ] {
      let host = InternetProtocolVersion4Address::from_octets(address);
      let Ok(subnet) = InternetProtocolVersion4Subnet::new(host, prefix);
      assert_eq!(
        subnet.netmask(),
        Ok(InternetProtocolVersion4Address::from_octets(mask))
      );
    }
  }

  #[test]
  fn test_cidr_broadcast() {
    for (address, prefix, broadcast) in [
      ([0; 4], 0, Some([255; 4])),
      ([0, 0, 0, 1], 24, Some([0, 0, 0, 255])),
      ([0; 4], 32, None),
      ([127, 0, 0, 0], 8, Some([127, 255, 255, 255])),
      ([192, 168, 0, 0], 16, Some([192, 168, 255, 255])),
      ([192, 168, 1, 1], 16, Some([192, 168, 255, 255])),
      ([192, 168, 1, 1], 17, Some([192, 168, 127, 255])),
      ([172, 16, 0, 1], 12, Some([172, 31, 255, 255])),
      ([255, 255, 255, 1], 24, Some([255; 4])),
      ([255, 255, 255, 254], 31, None),
      ([255; 4], 32, None),
    ] {
      let host = InternetProtocolVersion4Address::from_octets(address);
      let Ok(subnet) = InternetProtocolVersion4Subnet::new(host, prefix);
      assert_eq!(
        subnet.broadcast(),
        Ok(broadcast.map(InternetProtocolVersion4Address::from_octets))
      );
    }
  }

  #[test]
  fn test_cidr_network() {
    for (address, prefix, network) in [
      ([0; 4], 0, [0; 4]),
      ([0, 0, 0, 1], 24, [0; 4]),
      ([0; 4], 32, [0; 4]),
      ([127, 0, 0, 0], 8, [127, 0, 0, 0]),
      ([192, 168, 0, 0], 16, [192, 168, 0, 0]),
      ([192, 168, 1, 1], 16, [192, 168, 0, 0]),
      ([192, 168, 1, 1], 17, [192, 168, 0, 0]),
      ([172, 16, 0, 1], 12, [172, 16, 0, 0]),
      ([255, 255, 255, 1], 24, [255, 255, 255, 0]),
      ([255; 4], 32, [255; 4]),
    ] {
      let host = InternetProtocolVersion4Address::from_octets(address);
      let Ok(subnet) = InternetProtocolVersion4Subnet::new(host, prefix);
      let Ok(expected) = InternetProtocolVersion4Subnet::new(
        InternetProtocolVersion4Address::from_octets(network),
        prefix,
      );
      assert_eq!(subnet.network(), Ok(expected));
    }
  }
}
