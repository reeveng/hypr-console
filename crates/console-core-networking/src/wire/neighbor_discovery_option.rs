use console_core_arithmetic::WithinLimitsAdd;
use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::time::Duration;
use crate::wire::{
  InternetProtocolVersion6Address, InternetProtocolVersion6AddressExt,
  InternetProtocolVersion6Packet, InternetProtocolVersion6Representation,
  MAX_HARDWARE_ADDRESS_LEN,
};

use crate::wire::RawHardwareAddress;

enum_with_unknown! {
    pub enum NeighborDiscoveryOptionType(u8) {
        SourceLinkLayerAddr = 0x1,
        TargetLinkLayerAddr = 0x2,
        PrefixInformation   = 0x3,
        RedirectedHeader    = 0x4,
        Mtu                 = 0x5
    }
}

impl fmt::Display for NeighborDiscoveryOptionType {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self {
      NeighborDiscoveryOptionType::SourceLinkLayerAddr => write!(f, "source link-layer address"),
      NeighborDiscoveryOptionType::TargetLinkLayerAddr => write!(f, "target link-layer address"),
      NeighborDiscoveryOptionType::PrefixInformation => write!(f, "prefix information"),
      NeighborDiscoveryOptionType::RedirectedHeader => write!(f, "redirected header"),
      NeighborDiscoveryOptionType::Mtu => write!(f, "mtu"),
      NeighborDiscoveryOptionType::Unknown(id) => write!(f, "{id}"),
    }
  }
}

wire_flags! {

    pub struct NeighborDiscoveryPrefixInfoFlags {
        const ON_LINK  = 0b10000000;
        const ADDRCONF = 0b01000000;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct NeighborDiscoveryOption<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: u32 = 0;

  pub const LENGTH: u32 = 1;

  pub const MIN_OPT_LEN: u32 = 8;

  pub fn data(length: u8) -> core::result::Result<Field, console_core_never::Never> {
    Ok(2..u32::wrapping_mul(u32::from(length), 8))
  }

  pub const PREFIX_LEN: u32 = 2;

  pub const FLAGS: u32 = 3;

  pub const VALID_LT: Field = 4..8;

  pub const PREF_LT: Field = 8..12;

  pub const PREF_RESERVED: Field = 12..16;

  pub const PREFIX: Field = 16..32;

  pub const REDIRECTED_RESERVED: Field = 2..8;
  pub const REDIR_MIN_SZ: u32 = 48;

  pub const MTU: Field = 4..8;
}

impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<NeighborDiscoveryOption<T>, console_core_never::Never> {
    Ok(NeighborDiscoveryOption { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<NeighborDiscoveryOption<T>> {
    let Ok(opt) = Self::new_unchecked(buffer);
    opt.check_len()?;

    {
      let Ok(data_len) = opt.data_len();

      match data_len {
        0 => {
          return Err(Error);
        }
        1.. => {}
      }
    }

    Ok(opt)
  }

  pub fn check_len(&self) -> Result<()> {
    let data = self.buffer.as_ref();
    let len = {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    };

    match crate::explicit_answers::Flag::from(len < field::MIN_OPT_LEN) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => {
        let Ok(data_range) = field::data({
          let Ok(byte) = crate::slice_storage::byte(data, field::LENGTH);
          byte
        });

        match len.cmp(&data_range.end) {
          core::cmp::Ordering::Less => Err(Error),
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
            let Ok(option_type) = self.option_type();

            let minimum = match option_type {
              NeighborDiscoveryOptionType::SourceLinkLayerAddr
              | NeighborDiscoveryOptionType::TargetLinkLayerAddr
              | NeighborDiscoveryOptionType::Mtu
              | NeighborDiscoveryOptionType::Unknown(_) => 8,
              NeighborDiscoveryOptionType::PrefixInformation => field::PREFIX.end,
              NeighborDiscoveryOptionType::RedirectedHeader => field::REDIR_MIN_SZ,
            };

            match data_range.end.cmp(&minimum) {
              core::cmp::Ordering::Less => Err(Error),
              core::cmp::Ordering::Greater | core::cmp::Ordering::Equal => Ok(()),
            }
          }
        }
      }
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn option_type(
    &self,
  ) -> core::result::Result<NeighborDiscoveryOptionType, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(NeighborDiscoveryOptionType::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::TYPE);
      byte
    }))
  }

  #[inline]
  pub fn data_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::LENGTH)
  }
}

impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn link_layer_addr(
    &self,
  ) -> core::result::Result<RawHardwareAddress, console_core_never::Never> {
    let Ok(data_len) = self.data_len();
    let len =
      MAX_HARDWARE_ADDRESS_LEN.min(u32::wrapping_mul(u32::from(data_len), 8).wrapping_sub(2));
    let data = self.buffer.as_ref();
    let Ok(raw_hardware_address) = RawHardwareAddress::from_bytes({
      let Ok(part) = crate::slice_storage::region(data, 2..u32::wrapping_add(len, 2));
      part
    });

    Ok(raw_hardware_address)
  }
}

impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn mtu(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::MTU);
        part
      });
      explicit_value
    })
  }
}

impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn prefix_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    crate::slice_storage::byte(self.buffer.as_ref(), field::PREFIX_LEN)
  }

  #[inline]
  pub fn prefix_flags(
    &self,
  ) -> core::result::Result<NeighborDiscoveryPrefixInfoFlags, console_core_never::Never> {
    let Ok(flags) = NeighborDiscoveryPrefixInfoFlags::from_bits_truncate({
      let Ok(byte) = crate::slice_storage::byte(self.buffer.as_ref(), field::FLAGS);
      byte
    });

    Ok(flags)
  }

  #[inline]
  pub fn valid_lifetime(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(duration) = Duration::from_secs(u64::from({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::VALID_LT);
        part
      });
      explicit_value
    }));

    Ok(duration)
  }

  #[inline]
  pub fn preferred_lifetime(&self) -> core::result::Result<Duration, console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(duration) = Duration::from_secs(u64::from({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::PREF_LT);
        part
      });
      explicit_value
    }));

    Ok(duration)
  }

  #[inline]
  pub fn prefix(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::PREFIX);
        part
      });
      bytes
    }))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> NeighborDiscoveryOption<&'a T> {
  #[inline]
  pub fn data(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(len) = self.data_len();
    let data = self.buffer.as_ref();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::data(len);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn set_option_type(
    &mut self,
    value: NeighborDiscoveryOptionType,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
          crate::wire::neighbor_discovery_option::NeighborDiscoveryOptionType,
        >>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::TYPE, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_data_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::LENGTH, octet);
      };
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn set_link_layer_addr(
    &mut self,
    addr: RawHardwareAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(length) = addr.len();

      {
        let Ok(()) = crate::slice_storage::copy(
          {
            let Ok(part) = crate::slice_storage::region_mut(data, 2..length.wrapping_add(2));
            part
          },
          {
            let Ok(explicit_value) = addr.as_bytes();
            explicit_value
          },
        );
      }
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn set_mtu(&mut self, value: u32) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::MTU);
          part
        },
        value,
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn set_prefix_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(self.buffer.as_mut(), field::PREFIX_LEN, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_prefix_flags(
    &mut self,
    flags: NeighborDiscoveryPrefixInfoFlags,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(bits) = flags.bits();

      {
        let octet = bits;
        let Ok(()) = crate::slice_storage::put(self.buffer.as_mut(), field::FLAGS, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_valid_lifetime(
    &mut self,
    time: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(secs) = time.secs();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::VALID_LT);
          part
        },
        match console_core_number_conversion::wrapped::<_, u32>(secs) {
          Ok(converted_position) => converted_position,
        },
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_preferred_lifetime(
    &mut self,
    time: Duration,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(secs) = time.secs();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::PREF_LT);
          part
        },
        match console_core_number_conversion::wrapped::<_, u32>(secs) {
          Ok(converted_position) => converted_position,
        },
      );
    };

    Ok(())
  }

  #[inline]
  pub fn clear_prefix_reserved(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::PREF_RESERVED);
          part
        },
        0,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_prefix(
    &mut self,
    addr: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::PREFIX);
          part
        },
        &addr.octets(),
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  #[inline]
  pub fn clear_redirected_reserved(
    &mut self,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(reserved) = crate::slice_storage::region_mut(data, field::REDIRECTED_RESERVED);
      reserved.fill(0);
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> NeighborDiscoveryOption<&mut T> {
  #[inline]
  pub fn data_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(len) = self.data_len();
    let data = self.buffer.as_mut();

    Ok({
      let Ok(part) = crate::slice_storage::region_mut(data, {
        let Ok(explicit_value) = field::data(len);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for NeighborDiscoveryOption<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match NeighborDiscoveryOptionRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "NDISC Option ({err})")?;
        Ok(())
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct NeighborDiscoveryPrefixInformation {
  pub prefix_len: u8,
  pub flags: NeighborDiscoveryPrefixInfoFlags,
  pub valid_lifetime: Duration,
  pub preferred_lifetime: Duration,
  pub prefix: InternetProtocolVersion6Address,
}

impl NeighborDiscoveryPrefixInformation {
  pub fn is_valid_prefix_info(
    &self,
  ) -> core::result::Result<crate::explicit_answers::PrefixValidity, console_core_never::Never>
  {
    Ok(crate::explicit_answers::PrefixValidity::from({
      let Ok(membership) = self
        .flags
        .contains(NeighborDiscoveryPrefixInfoFlags::ADDRCONF);
      matches!(membership, crate::explicit_answers::Membership::Contained)
        && {
          let Ok(link_local) = self.prefix.is_link_local();
          !matches!(link_local, crate::explicit_answers::LinkLocal::LinkLocal)
        }
        && self.preferred_lifetime <= self.valid_lifetime
    }))
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct NeighborDiscoveryRedirectedHeader<'a> {
  pub header: InternetProtocolVersion6Representation,
  pub data: &'a [u8],
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum NeighborDiscoveryOptionRepresentation<'a> {
  SourceLinkLayerAddr(RawHardwareAddress),
  TargetLinkLayerAddr(RawHardwareAddress),
  PrefixInformation(NeighborDiscoveryPrefixInformation),
  RedirectedHeader(NeighborDiscoveryRedirectedHeader<'a>),
  Mtu(u32),
  Unknown {
    type_: u8,
    length: u8,
    data: &'a [u8],
  },
}

impl<'a> NeighborDiscoveryOptionRepresentation<'a> {
  pub fn parse<T>(
    opt: &NeighborDiscoveryOption<&'a T>,
  ) -> Result<NeighborDiscoveryOptionRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    opt.check_len()?;

    let Ok(option_type) = opt.option_type();

    match option_type {
      NeighborDiscoveryOptionType::SourceLinkLayerAddr => {
        let match_value = {
          let Ok(data_len) = opt.data_len();
          data_len.cmp(&1)
        };

        match match_value {
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
            let Ok(link_layer_addr) = opt.link_layer_addr();

            Ok(NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(
              link_layer_addr,
            ))
          }
          core::cmp::Ordering::Less => Err(Error),
        }
      }
      NeighborDiscoveryOptionType::TargetLinkLayerAddr => {
        let match_value = {
          let Ok(data_len) = opt.data_len();
          data_len.cmp(&1)
        };

        match match_value {
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
            let Ok(link_layer_addr) = opt.link_layer_addr();

            Ok(NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(
              link_layer_addr,
            ))
          }
          core::cmp::Ordering::Less => Err(Error),
        }
      }
      NeighborDiscoveryOptionType::PrefixInformation => {
        let match_value = {
          let Ok(data_len) = opt.data_len();
          data_len.cmp(&4)
        };

        match match_value {
          core::cmp::Ordering::Equal => {
            let Ok(prefix_len) = opt.prefix_len();
            let Ok(flags) = opt.prefix_flags();
            let Ok(valid_lifetime) = opt.valid_lifetime();
            let Ok(preferred_lifetime) = opt.preferred_lifetime();
            let Ok(prefix) = opt.prefix();

            Ok(NeighborDiscoveryOptionRepresentation::PrefixInformation(
              NeighborDiscoveryPrefixInformation {
                prefix_len,
                flags,
                valid_lifetime,
                preferred_lifetime,
                prefix,
              },
            ))
          }
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Err(Error),
        }
      }
      NeighborDiscoveryOptionType::RedirectedHeader => {
        let match_value = {
          let Ok(data_len) = opt.data_len();
          data_len.cmp(&6)
        };

        match match_value {
          core::cmp::Ordering::Less => Err(Error),
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
            let Ok(data) = opt.data();
            let Ok(reserved) =
              console_core_number_conversion::fitted::<_, u32>(field::REDIRECTED_RESERVED.len());
            let Ok(redirected_packet) = crate::slice_storage::region(data, reserved..);

            let ip_packet = InternetProtocolVersion6Packet::new_checked(redirected_packet)?;
            let ip_repr = InternetProtocolVersion6Representation::parse(&ip_packet)?;

            Ok(NeighborDiscoveryOptionRepresentation::RedirectedHeader(
              NeighborDiscoveryRedirectedHeader {
                header: ip_repr,

                data: {
                  let Ok(header) = ip_repr.buffer_len();
                  let Ok(range) = console_core_number_conversion::indices(
                    header..header.within_limits_add(ip_repr.payload_len),
                  );

                  redirected_packet.get(range).ok_or(Error)?
                },
              },
            ))
          }
        }
      }
      NeighborDiscoveryOptionType::Mtu => {
        let match_value = {
          let Ok(data_len) = opt.data_len();
          data_len.cmp(&1)
        };

        match match_value {
          core::cmp::Ordering::Equal => {
            let Ok(mtu) = opt.mtu();

            Ok(NeighborDiscoveryOptionRepresentation::Mtu(mtu))
          }
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => Err(Error),
        }
      }
      NeighborDiscoveryOptionType::Unknown(id) => {
        let Ok(data_len) = opt.data_len();

        match data_len {
          1.. => {
            let Ok(length) = opt.data_len();
            let Ok(data) = opt.data();

            Ok(NeighborDiscoveryOptionRepresentation::Unknown {
              type_: id,
              length,
              data,
            })
          }
          0 => Err(Error),
        }
      }
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      &NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr)
      | &NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(addr) => {
        let Ok(addr_length) = addr.len();
        let len = u32::wrapping_add(2, addr_length);

        u32::wrapping_mul(len.div_ceil(8), 8)
      }
      &NeighborDiscoveryOptionRepresentation::PrefixInformation(_) => field::PREFIX.end,
      &NeighborDiscoveryOptionRepresentation::RedirectedHeader(
        NeighborDiscoveryRedirectedHeader { header, data },
      ) => {
        let Ok(buffer_len) = header.buffer_len();

        u32::wrapping_mul(
          u32::wrapping_add(buffer_len.wrapping_add(8), {
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          })
          .div_ceil(8),
          8,
        )
      }
      &NeighborDiscoveryOptionRepresentation::Mtu(_) => field::MTU.end,
      &NeighborDiscoveryOptionRepresentation::Unknown { length, .. } => {
        {
          let Ok(explicit_value) = field::data(length);
          explicit_value
        }
        .end
      }
    })
  }

  pub fn emit<T>(
    &self,
    opt: &mut NeighborDiscoveryOption<&'a mut T>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match *self {
      NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr) => {
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::SourceLinkLayerAddr);
        let Ok(addr_length) = addr.len();
        let opt_len = addr_length.wrapping_add(2);
        let Ok(()) = opt.set_data_len(
          match console_core_number_conversion::wrapped::<_, u8>(opt_len.div_ceil(8)) {
            Ok(converted_position) => converted_position,
          },
        );
        let Ok(()) = opt.set_link_layer_addr(addr);
      }
      NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(addr) => {
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::TargetLinkLayerAddr);
        let Ok(addr_length) = addr.len();
        let opt_len = addr_length.wrapping_add(2);
        let Ok(()) = opt.set_data_len(
          match console_core_number_conversion::wrapped::<_, u8>(opt_len.div_ceil(8)) {
            Ok(converted_position) => converted_position,
          },
        );
        let Ok(()) = opt.set_link_layer_addr(addr);
      }
      NeighborDiscoveryOptionRepresentation::PrefixInformation(
        NeighborDiscoveryPrefixInformation {
          prefix_len,
          flags,
          valid_lifetime,
          preferred_lifetime,
          prefix,
        },
      ) => {
        let Ok(()) = opt.clear_prefix_reserved();
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::PrefixInformation);
        let Ok(()) = opt.set_data_len(4);
        let Ok(()) = opt.set_prefix_len(prefix_len);
        let Ok(()) = opt.set_prefix_flags(flags);
        let Ok(()) = opt.set_valid_lifetime(valid_lifetime);
        let Ok(()) = opt.set_preferred_lifetime(preferred_lifetime);
        let Ok(()) = opt.set_prefix(prefix);
      }
      NeighborDiscoveryOptionRepresentation::RedirectedHeader(
        NeighborDiscoveryRedirectedHeader { header, data },
      ) => {
        let Ok(()) = opt.clear_redirected_reserved();
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::RedirectedHeader);
        let Ok(buffer_len) = header.buffer_len();
        let Ok(()) = opt.set_data_len(
          match console_core_number_conversion::wrapped::<_, u8>(
            buffer_len
              .wrapping_add(8)
              .wrapping_add({
                let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
                length
              })
              .div_ceil(8),
          ) {
            Ok(converted_position) => converted_position,
          },
        );
        let Ok(data_mut) = opt.data_mut();
        let mut packet = {
          let Ok(part) = crate::slice_storage::region_mut(
            data_mut,
            u32::wrapping_sub(field::REDIRECTED_RESERVED.end, 2)..,
          );
          part
        };
        let Ok(mut ip_packet) = InternetProtocolVersion6Packet::new_unchecked(&mut packet);
        let Ok(()) = header.emit(&mut ip_packet);
        let Ok(payload_mut) = ip_packet.payload_mut();
        let Ok(()) = crate::slice_storage::copy(payload_mut, data);
      }
      NeighborDiscoveryOptionRepresentation::Mtu(mtu) => {
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::Mtu);
        let Ok(()) = opt.set_data_len(1);
        let Ok(()) = opt.set_mtu(mtu);
      }
      NeighborDiscoveryOptionRepresentation::Unknown {
        type_: id,
        length,
        data,
      } => {
        let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::Unknown(id));
        let Ok(()) = opt.set_data_len(length);
        let Ok(data_mut) = opt.data_mut();
        let Ok(()) = crate::slice_storage::copy(data_mut, data);
      }
    };

    Ok(())
  }
}

impl<'a> fmt::Display for NeighborDiscoveryOptionRepresentation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "NDISC Option: ")?;

    match *self {
      NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(addr) => {
        write!(f, "SourceLinkLayer addr={addr}")
      }
      NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(addr) => {
        write!(f, "TargetLinkLayer addr={addr}")
      }
      NeighborDiscoveryOptionRepresentation::PrefixInformation(
        NeighborDiscoveryPrefixInformation {
          prefix, prefix_len, ..
        },
      ) => {
        write!(f, "PrefixInformation prefix={prefix}/{prefix_len}")
      }
      NeighborDiscoveryOptionRepresentation::RedirectedHeader(
        NeighborDiscoveryRedirectedHeader { header, .. },
      ) => {
        write!(f, "RedirectedHeader header={header}")
      }
      NeighborDiscoveryOptionRepresentation::Mtu(mtu) => {
        write!(f, "MTU mtu={mtu}")
      }
      NeighborDiscoveryOptionRepresentation::Unknown {
        type_: id, length, ..
      } => {
        write!(f, "Unknown({id}) length={length}")
      }
    }
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for NeighborDiscoveryOption<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match NeighborDiscoveryOption::new_checked(buffer) {
      Err(err) => write!(f, "{indent}({err})"),
      Ok(neighbor_discovery) => {
        match NeighborDiscoveryOptionRepresentation::parse(&neighbor_discovery) {
          Err(crate::wire::Error) => Ok(()),
          Ok(repr) => {
            write!(f, "{indent}{repr}")
          }
        }
      }
    }
  }
}

#[cfg(test)]
mod test {
  use super::Error;
  use super::{
    NeighborDiscoveryOption, NeighborDiscoveryOptionRepresentation, NeighborDiscoveryOptionType,
    NeighborDiscoveryPrefixInfoFlags, NeighborDiscoveryPrefixInformation,
  };
  use crate::time::Duration;
  use crate::wire::InternetProtocolVersion6Address;

  use crate::wire::EthernetAddress;

  static PREFIX_OPT_BYTES: [u8; 32] = [
    0x03, 0x04, 0x40, 0xc0, 0x00, 0x00, 0x03, 0x84, 0x00, 0x00, 0x03, 0xe8, 0x00, 0x00, 0x00,
    0x00, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01,
  ];

  #[test]
  fn test_deconstruct() {
    let Ok(opt) = NeighborDiscoveryOption::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(
      &PREFIX_OPT_BYTES,
    ));
    let Ok(option_type) = opt.option_type();
    assert_eq!(option_type, NeighborDiscoveryOptionType::PrefixInformation);
    let Ok(data_len) = opt.data_len();
    assert_eq!(data_len, 4);
    let Ok(prefix_len) = opt.prefix_len();
    assert_eq!(prefix_len, 64);
    let Ok(prefix_flags) = opt.prefix_flags();
    assert_eq!(
      prefix_flags,
      NeighborDiscoveryPrefixInfoFlags::ON_LINK | NeighborDiscoveryPrefixInfoFlags::ADDRCONF
    );
    let Ok(valid_lifetime) = opt.valid_lifetime();
    let Ok(duration) = Duration::from_secs(900);
    assert_eq!(valid_lifetime, duration);
    let Ok(preferred_lifetime) = opt.preferred_lifetime();
    assert_eq!(preferred_lifetime, {
      let Ok(explicit_value) = Duration::from_secs(1000);
      explicit_value
    });
    let Ok(prefix) = opt.prefix();
    assert_eq!(
      prefix,
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)
    );
  }

  #[test]
  fn test_construct() {
    let mut bytes = [0x00; 32];
    let Ok(mut opt) = NeighborDiscoveryOption::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = opt.set_option_type(NeighborDiscoveryOptionType::PrefixInformation);
    let Ok(()) = opt.set_data_len(4);
    let Ok(()) = opt.set_prefix_len(64);
    let Ok(()) = opt.set_prefix_flags(
      NeighborDiscoveryPrefixInfoFlags::ON_LINK | NeighborDiscoveryPrefixInfoFlags::ADDRCONF,
    );
    let Ok(duration) = Duration::from_secs(900);
    let Ok(()) = opt.set_valid_lifetime(duration);
    let Ok(()) = opt.set_preferred_lifetime({
      let Ok(explicit_value) = Duration::from_secs(1000);
      explicit_value
    });
    let Ok(()) = opt.set_prefix(InternetProtocolVersion6Address::new(
      0xfe80, 0, 0, 0, 0, 0, 0, 1,
    ));
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&PREFIX_OPT_BYTES),
      &*{
        let Ok(explicit_value) = opt.into_inner();
        explicit_value
      }
    );
  }

  #[test]
  fn test_short_packet() {
    assert_eq!(
      NeighborDiscoveryOption::new_checked(&[0x00, 0x00]),
      Err(Error)
    );
    let bytes = [0x03, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(NeighborDiscoveryOption::new_checked(&bytes), Err(Error));
  }

  #[test]
  fn test_repr_parse_link_layer_opt_ethernet() {
    let mut bytes = [0x01, 0x01, 0x54, 0x52, 0x00, 0x12, 0x23, 0x34];
    let addr = EthernetAddress([0x54, 0x52, 0x00, 0x12, 0x23, 0x34]);

    {
      let Ok(neighbor_discovery_option) = NeighborDiscoveryOption::new_unchecked(&bytes);
      assert_eq!(
        NeighborDiscoveryOptionRepresentation::parse(&neighbor_discovery_option),
        Ok(NeighborDiscoveryOptionRepresentation::SourceLinkLayerAddr(
          <crate::wire::RawHardwareAddress as ::core::convert::From<
            crate::wire::ethernet::EthernetAddress,
          >>::from(addr)
        ))
      );
    }

    *{
      let [_explicit_part, ..] = &mut bytes;
      _explicit_part
    } = 0x02;

    {
      let Ok(neighbor_discovery_option) = NeighborDiscoveryOption::new_unchecked(&bytes);
      assert_eq!(
        NeighborDiscoveryOptionRepresentation::parse(&neighbor_discovery_option),
        Ok(NeighborDiscoveryOptionRepresentation::TargetLinkLayerAddr(
          <crate::wire::RawHardwareAddress as ::core::convert::From<
            crate::wire::ethernet::EthernetAddress,
          >>::from(addr)
        ))
      );
    }
  }

  #[test]
  fn test_repr_parse_prefix_info() {
    let Ok(valid_lifetime) = Duration::from_secs(900);
    let Ok(preferred_lifetime) = Duration::from_secs(1000);
    let repr = NeighborDiscoveryOptionRepresentation::PrefixInformation(
      NeighborDiscoveryPrefixInformation {
        prefix_len: 64,
        flags: NeighborDiscoveryPrefixInfoFlags::ON_LINK
          | NeighborDiscoveryPrefixInfoFlags::ADDRCONF,
        valid_lifetime,
        preferred_lifetime,
        prefix: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
      },
    );
    let Ok(neighbor_discovery_option) = NeighborDiscoveryOption::new_unchecked(&PREFIX_OPT_BYTES);
    assert_eq!(
      NeighborDiscoveryOptionRepresentation::parse(&neighbor_discovery_option),
      Ok(repr)
    );
  }

  #[test]
  fn test_repr_emit_prefix_info() {
    let mut bytes = [0x2a; 32];
    let Ok(valid_lifetime) = Duration::from_secs(900);
    let Ok(preferred_lifetime) = Duration::from_secs(1000);
    let repr = NeighborDiscoveryOptionRepresentation::PrefixInformation(
      NeighborDiscoveryPrefixInformation {
        prefix_len: 64,
        flags: NeighborDiscoveryPrefixInfoFlags::ON_LINK
          | NeighborDiscoveryPrefixInfoFlags::ADDRCONF,
        valid_lifetime,
        preferred_lifetime,
        prefix: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
      },
    );
    let Ok(mut opt) = NeighborDiscoveryOption::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut opt);
    let Ok(inner) = opt.into_inner();
    assert_eq!(
      {
        let _explicit_part = &*inner;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      },
      ::core::convert::AsRef::<[_]>::as_ref(&PREFIX_OPT_BYTES)
    );
  }

  #[test]
  fn test_repr_parse_mtu() {
    let bytes = [0x05, 0x01, 0x00, 0x00, 0x00, 0x00, 0x05, 0xdc];
    let Ok(neighbor_discovery_option) = NeighborDiscoveryOption::new_unchecked(&bytes);
    assert_eq!(
      NeighborDiscoveryOptionRepresentation::parse(&neighbor_discovery_option),
      Ok(NeighborDiscoveryOptionRepresentation::Mtu(1500))
    );
  }
}
