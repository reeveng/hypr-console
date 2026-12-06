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
    /// NDISC Option Type
    pub enum Type(u8) {
        /// Source Link-layer Address
        SourceLinkLayerAddr = 0x1,
        /// Target Link-layer Address
        TargetLinkLayerAddr = 0x2,
        /// Prefix Information
        PrefixInformation   = 0x3,
        /// Redirected Header
        RedirectedHeader    = 0x4,
        /// MTU
        Mtu                 = 0x5
    }
}

impl fmt::Display for Type {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self {
      Type::SourceLinkLayerAddr => write!(f, "source link-layer address"),
      Type::TargetLinkLayerAddr => write!(f, "target link-layer address"),
      Type::PrefixInformation => write!(f, "prefix information"),
      Type::RedirectedHeader => write!(f, "redirected header"),
      Type::Mtu => write!(f, "mtu"),
      Type::Unknown(id) => write!(f, "{id}"),
    }
  }
}

wire_flags! {

    pub struct PrefixInfoFlags {
        const ON_LINK  = 0b10000000;
        const ADDRCONF = 0b01000000;
    }
}

/// A read/write wrapper around an [NDISC Option].
///
/// [NDISC Option]: https://tools.ietf.org/html/rfc4861#section-4.6
#[derive(Debug, PartialEq, Eq)]
pub struct NeighborDiscoveryOption<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  #![allow(non_snake_case)]

  use crate::wire::field::*;

  pub const TYPE: usize = 0;

  pub const LENGTH: usize = 1;

  pub const MIN_OPT_LEN: usize = 8;

  #[must_use]
  pub const fn DATA(length: u8) -> Field {
    2..length as usize * 8
  }

  pub const PREFIX_LEN: usize = 2;

  pub const FLAGS: usize = 3;

  pub const VALID_LT: Field = 4..8;

  pub const PREF_LT: Field = 8..12;

  pub const PREF_RESERVED: Field = 12..16;

  pub const PREFIX: Field = 16..32;

  pub const REDIRECTED_RESERVED: Field = 2..8;
  pub const REDIR_MIN_SZ: usize = 48;

  pub const MTU: Field = 4..8;
}

/// Core getter methods relevant to any type of NDISC option.
impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  /// Create a raw octet buffer with an NDISC Option structure.
  #[must_use]
  pub const fn new_unchecked(buffer: T) -> NeighborDiscoveryOption<T> {
    NeighborDiscoveryOption { buffer }
  }

  /// Shorthand for a combination of [new_unchecked] and [check_len].
  ///
  /// [new_unchecked]: #method.new_unchecked
  /// [check_len]: #method.check_len
  pub fn new_checked(buffer: T) -> Result<NeighborDiscoveryOption<T>> {
    let opt = Self::new_unchecked(buffer);
    opt.check_len()?;

    match { ::core::primitive::bool::then_some(opt.data_len() == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    Ok(opt)
  }

  /// Ensure that no accessor method will panic if called.
  /// Returns `Err(Error)` if the buffer is too short.
  ///
  /// The result of this check is invalidated by calling [set_data_len].
  ///
  /// [set_data_len]: #method.set_data_len
  pub fn check_len(&self) -> Result<()> {
    let data = self.buffer.as_ref();
    let len = data.len();

    match { ::core::primitive::bool::then_some(len < field::MIN_OPT_LEN, ()) } {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => {
        let data_range = field::DATA(data[field::LENGTH]);

        match { ::core::primitive::bool::then_some(len < data_range.end, ()) } {
          ::core::option::Option::Some(()) => Err(Error),
          ::core::option::Option::None => match self.option_type() {
            Type::SourceLinkLayerAddr | Type::TargetLinkLayerAddr | Type::Mtu => Ok(()),
            Type::PrefixInformation if data_range.end >= field::PREFIX.end => Ok(()),
            Type::RedirectedHeader if data_range.end >= field::REDIR_MIN_SZ => Ok(()),
            Type::Unknown(_) => Ok(()),
            _ => Err(Error),
          },
        }
      }
    }
  }

  /// Consume the NDISC option, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Return the option type.
  #[inline]
  #[must_use]
  pub fn option_type(&self) -> Type {
    let data = self.buffer.as_ref();
    Type::from(data[field::TYPE])
  }

  /// Return the length of the data.
  #[inline]
  #[must_use]
  pub fn data_len(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::LENGTH]
  }
}

/// Getter methods only relevant for Source/Target Link-layer Address options.
impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  /// Return the Source/Target Link-layer Address.
  #[inline]
  #[must_use]
  pub fn link_layer_addr(&self) -> RawHardwareAddress {
    let len = MAX_HARDWARE_ADDRESS_LEN.min(
      ::core::primitive::usize::wrapping_mul(
        <usize as ::core::convert::From<::core::primitive::u8>>::from(self.data_len()),
        8,
      ) - 2,
    );
    let data = self.buffer.as_ref();
    RawHardwareAddress::from_bytes(&data[2..len + 2])
  }
}

/// Getter methods only relevant for the MTU option.
impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  /// Return the MTU value.
  #[inline]
  #[must_use]
  pub fn mtu(&self) -> u32 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u32(&data[field::MTU])
  }
}

/// Getter methods only relevant for the Prefix Information option.
impl<T: AsRef<[u8]>> NeighborDiscoveryOption<T> {
  /// Return the prefix length.
  #[inline]
  #[must_use]
  pub fn prefix_len(&self) -> u8 {
    self.buffer.as_ref()[field::PREFIX_LEN]
  }

  /// Return the prefix information flags.
  #[inline]
  #[must_use]
  pub fn prefix_flags(&self) -> PrefixInfoFlags {
    PrefixInfoFlags::from_bits_truncate(self.buffer.as_ref()[field::FLAGS])
  }

  /// Return the valid lifetime of the prefix.
  #[inline]
  #[must_use]
  pub fn valid_lifetime(&self) -> Duration {
    let data = self.buffer.as_ref();
    Duration::from_secs(
      <u64 as ::core::convert::From<::core::primitive::u32>>::from(NetworkEndian::read_u32(
        &data[field::VALID_LT],
      )),
    )
  }

  /// Return the preferred lifetime of the prefix.
  #[inline]
  #[must_use]
  pub fn preferred_lifetime(&self) -> Duration {
    let data = self.buffer.as_ref();
    Duration::from_secs(
      <u64 as ::core::convert::From<::core::primitive::u32>>::from(NetworkEndian::read_u32(
        &data[field::PREF_LT],
      )),
    )
  }

  /// Return the prefix.
  #[inline]
  #[must_use]
  pub fn prefix(&self) -> InternetProtocolVersion6Address {
    let data = self.buffer.as_ref();
    InternetProtocolVersion6Address::from_octets(data[field::PREFIX].try_into().unwrap())
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> NeighborDiscoveryOption<&'a T> {
  /// Return the option data.
  #[inline]
  #[must_use]
  pub fn data(&self) -> &'a [u8] {
    let len = self.data_len();
    let data = self.buffer.as_ref();
    &data[field::DATA(len)]
  }
}

/// Core setter methods relevant to any type of NDISC option.
impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  /// Set the option type.
  #[inline]
  pub fn set_option_type(&mut self, value: Type) {
    let data = self.buffer.as_mut();
    data[field::TYPE] = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::neighbor_discovery_option::Type,
    >>::from(value);
  }

  /// Set the option data length.
  #[inline]
  pub fn set_data_len(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::LENGTH] = value;
  }
}

/// Setter methods only relevant for Source/Target Link-layer Address options.
impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  /// Set the Source/Target Link-layer Address.
  #[inline]
  pub fn set_link_layer_addr(&mut self, addr: RawHardwareAddress) {
    let data = self.buffer.as_mut();
    data[2..2 + addr.len()].copy_from_slice(addr.as_bytes())
  }
}

/// Setter methods only relevant for the MTU option.
impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  /// Set the MTU value.
  #[inline]
  pub fn set_mtu(&mut self, value: u32) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::MTU], value);
  }
}

/// Setter methods only relevant for the Prefix Information option.
impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  /// Set the prefix length.
  #[inline]
  pub fn set_prefix_len(&mut self, value: u8) {
    self.buffer.as_mut()[field::PREFIX_LEN] = value;
  }

  /// Set the prefix information flags.
  #[inline]
  pub fn set_prefix_flags(&mut self, flags: PrefixInfoFlags) {
    self.buffer.as_mut()[field::FLAGS] = flags.bits();
  }

  /// Set the valid lifetime of the prefix.
  #[inline]
  pub fn set_valid_lifetime(&mut self, time: Duration) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::VALID_LT], time.secs() as u32);
  }

  /// Set the preferred lifetime of the prefix.
  #[inline]
  pub fn set_preferred_lifetime(&mut self, time: Duration) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::PREF_LT], time.secs() as u32);
  }

  /// Clear the reserved bits.
  #[inline]
  pub fn clear_prefix_reserved(&mut self) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::PREF_RESERVED], 0);
  }

  /// Set the prefix.
  #[inline]
  pub fn set_prefix(&mut self, addr: InternetProtocolVersion6Address) {
    let data = self.buffer.as_mut();
    data[field::PREFIX].copy_from_slice(&addr.octets());
  }
}

/// Setter methods only relevant for the Redirected Header option.
impl<T: AsRef<[u8]> + AsMut<[u8]>> NeighborDiscoveryOption<T> {
  /// Clear the reserved bits.
  #[inline]
  pub fn clear_redirected_reserved(&mut self) {
    let data = self.buffer.as_mut();
    data[field::REDIRECTED_RESERVED].fill_with(|| 0);
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> NeighborDiscoveryOption<&mut T> {
  /// Return a mutable pointer to the option data.
  #[inline]
  pub fn data_mut(&mut self) -> &mut [u8] {
    let len = self.data_len();
    let data = self.buffer.as_mut();
    &mut data[field::DATA(len)]
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for NeighborDiscoveryOption<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match Representation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "NDISC Option ({err})")?;
        Ok(())
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct PrefixInformation {
  pub prefix_len: u8,
  pub flags: PrefixInfoFlags,
  pub valid_lifetime: Duration,
  pub preferred_lifetime: Duration,
  pub prefix: InternetProtocolVersion6Address,
}

impl PrefixInformation {
  /// Validates the prefix information option against check a, b, c in
  /// <https://www.rfc-editor.org/rfc/rfc4862#section-5.5.3>
  #[must_use]
  pub fn is_valid_prefix_info(&self) -> bool {
    self.flags.contains(PrefixInfoFlags::ADDRCONF)
      && !self.prefix.is_link_local()
      && self.preferred_lifetime <= self.valid_lifetime
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct RedirectedHeader<'a> {
  pub header: InternetProtocolVersion6Representation,
  pub data: &'a [u8],
}

/// A high-level representation of an NDISC Option.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Representation<'a> {
  SourceLinkLayerAddr(RawHardwareAddress),
  TargetLinkLayerAddr(RawHardwareAddress),
  PrefixInformation(PrefixInformation),
  RedirectedHeader(RedirectedHeader<'a>),
  Mtu(u32),
  Unknown {
    type_: u8,
    length: u8,
    data: &'a [u8],
  },
}

impl<'a> Representation<'a> {
  /// Parse an NDISC Option and return a high-level representation.
  pub fn parse<T>(opt: &NeighborDiscoveryOption<&'a T>) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    opt.check_len()?;

    match opt.option_type() {
      Type::SourceLinkLayerAddr => {
        match { ::core::primitive::bool::then_some(opt.data_len() >= 1, ()) } {
          ::core::option::Option::Some(()) => {
            Ok(Representation::SourceLinkLayerAddr(opt.link_layer_addr()))
          }
          ::core::option::Option::None => Err(Error),
        }
      }
      Type::TargetLinkLayerAddr => {
        match { ::core::primitive::bool::then_some(opt.data_len() >= 1, ()) } {
          ::core::option::Option::Some(()) => {
            Ok(Representation::TargetLinkLayerAddr(opt.link_layer_addr()))
          }
          ::core::option::Option::None => Err(Error),
        }
      }
      Type::PrefixInformation => {
        match { ::core::primitive::bool::then_some(opt.data_len() == 4, ()) } {
          ::core::option::Option::Some(()) => {
            Ok(Representation::PrefixInformation(PrefixInformation {
              prefix_len: opt.prefix_len(),
              flags: opt.prefix_flags(),
              valid_lifetime: opt.valid_lifetime(),
              preferred_lifetime: opt.preferred_lifetime(),
              prefix: opt.prefix(),
            }))
          }
          ::core::option::Option::None => Err(Error),
        }
      }
      Type::RedirectedHeader => {
        match { ::core::primitive::bool::then_some(opt.data_len() < 6, ()) } {
          ::core::option::Option::Some(()) => Err(Error),
          ::core::option::Option::None => {
            let redirected_packet = &opt.data()[field::REDIRECTED_RESERVED.len()..];

            let ip_packet = InternetProtocolVersion6Packet::new_checked(redirected_packet)?;
            let ip_repr = InternetProtocolVersion6Representation::parse(&ip_packet)?;

            Ok(Representation::RedirectedHeader(RedirectedHeader {
              header: ip_repr,
              data: &redirected_packet[ip_repr.buffer_len()..][..ip_repr.payload_len],
            }))
          }
        }
      }
      Type::Mtu => match { ::core::primitive::bool::then_some(opt.data_len() == 1, ()) } {
        ::core::option::Option::Some(()) => Ok(Representation::Mtu(opt.mtu())),
        ::core::option::Option::None => Err(Error),
      },
      Type::Unknown(id) => {
        match { ::core::primitive::bool::then_some(opt.data_len() != 0, ()) } {
          ::core::option::Option::Some(()) => Ok(Representation::Unknown {
            type_: id,
            length: opt.data_len(),
            data: opt.data(),
          }),
          ::core::option::Option::None => Err(Error),
        }
      }
    }
  }

  /// Return the length of a header that will be emitted from this high-level representation.
  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    match self {
      &Representation::SourceLinkLayerAddr(addr) | &Representation::TargetLinkLayerAddr(addr) => {
        let len = 2 + addr.len();

        len.div_ceil(8) * 8
      }
      &Representation::PrefixInformation(_) => field::PREFIX.end,
      &Representation::RedirectedHeader(RedirectedHeader { header, data }) => {
        (8 + header.buffer_len() + data.len()).div_ceil(8) * 8
      }
      &Representation::Mtu(_) => field::MTU.end,
      &Representation::Unknown { length, .. } => field::DATA(length).end,
    }
  }

  /// Emit a high-level representation into an NDISC Option.
  pub fn emit<T>(&self, opt: &mut NeighborDiscoveryOption<&'a mut T>)
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match *self {
      Representation::SourceLinkLayerAddr(addr) => {
        opt.set_option_type(Type::SourceLinkLayerAddr);
        let opt_len = addr.len() + 2;
        opt.set_data_len(opt_len.div_ceil(8) as u8);
        opt.set_link_layer_addr(addr);
      }
      Representation::TargetLinkLayerAddr(addr) => {
        opt.set_option_type(Type::TargetLinkLayerAddr);
        let opt_len = addr.len() + 2;
        opt.set_data_len(opt_len.div_ceil(8) as u8);
        opt.set_link_layer_addr(addr);
      }
      Representation::PrefixInformation(PrefixInformation {
        prefix_len,
        flags,
        valid_lifetime,
        preferred_lifetime,
        prefix,
      }) => {
        opt.clear_prefix_reserved();
        opt.set_option_type(Type::PrefixInformation);
        opt.set_data_len(4);
        opt.set_prefix_len(prefix_len);
        opt.set_prefix_flags(flags);
        opt.set_valid_lifetime(valid_lifetime);
        opt.set_preferred_lifetime(preferred_lifetime);
        opt.set_prefix(prefix);
      }
      Representation::RedirectedHeader(RedirectedHeader { header, data }) => {
        opt.clear_redirected_reserved();
        opt.set_option_type(Type::RedirectedHeader);
        opt.set_data_len((8 + header.buffer_len() + data.len()).div_ceil(8) as u8);
        let mut packet = &mut opt.data_mut()[field::REDIRECTED_RESERVED.end - 2..];
        let mut ip_packet = InternetProtocolVersion6Packet::new_unchecked(&mut packet);
        header.emit(&mut ip_packet);
        ip_packet.payload_mut().copy_from_slice(data);
      }
      Representation::Mtu(mtu) => {
        opt.set_option_type(Type::Mtu);
        opt.set_data_len(1);
        opt.set_mtu(mtu);
      }
      Representation::Unknown {
        type_: id,
        length,
        data,
      } => {
        opt.set_option_type(Type::Unknown(id));
        opt.set_data_len(length);
        opt.data_mut().copy_from_slice(data);
      }
    }
  }
}

impl<'a> fmt::Display for Representation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "NDISC Option: ")?;

    match *self {
      Representation::SourceLinkLayerAddr(addr) => {
        write!(f, "SourceLinkLayer addr={addr}")
      }
      Representation::TargetLinkLayerAddr(addr) => {
        write!(f, "TargetLinkLayer addr={addr}")
      }
      Representation::PrefixInformation(PrefixInformation {
        prefix, prefix_len, ..
      }) => {
        write!(f, "PrefixInformation prefix={prefix}/{prefix_len}")
      }
      Representation::RedirectedHeader(RedirectedHeader { header, .. }) => {
        write!(f, "RedirectedHeader header={header}")
      }
      Representation::Mtu(mtu) => {
        write!(f, "MTU mtu={mtu}")
      }
      Representation::Unknown {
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
      Ok(neighbor_discovery) => match Representation::parse(&neighbor_discovery) {
        Err(_) => Ok(()),
        Ok(repr) => {
          write!(f, "{indent}{repr}")
        }
      },
    }
  }
}

#[cfg(test)]
mod test {
  use super::Error;
  use super::{
    NeighborDiscoveryOption, PrefixInfoFlags, PrefixInformation, Representation, Type,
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
    let opt = NeighborDiscoveryOption::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(
      &PREFIX_OPT_BYTES,
    ));
    assert_eq!(opt.option_type(), Type::PrefixInformation);
    assert_eq!(opt.data_len(), 4);
    assert_eq!(opt.prefix_len(), 64);
    assert_eq!(
      opt.prefix_flags(),
      PrefixInfoFlags::ON_LINK | PrefixInfoFlags::ADDRCONF
    );
    assert_eq!(opt.valid_lifetime(), Duration::from_secs(900));
    assert_eq!(opt.preferred_lifetime(), Duration::from_secs(1000));
    assert_eq!(
      opt.prefix(),
      InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)
    );
  }

  #[test]
  fn test_construct() {
    let mut bytes = [0x00; 32];
    let mut opt = NeighborDiscoveryOption::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    opt.set_option_type(Type::PrefixInformation);
    opt.set_data_len(4);
    opt.set_prefix_len(64);
    opt.set_prefix_flags(PrefixInfoFlags::ON_LINK | PrefixInfoFlags::ADDRCONF);
    opt.set_valid_lifetime(Duration::from_secs(900));
    opt.set_preferred_lifetime(Duration::from_secs(1000));
    opt.set_prefix(InternetProtocolVersion6Address::new(
      0xfe80, 0, 0, 0, 0, 0, 0, 1,
    ));
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&PREFIX_OPT_BYTES),
      &*opt.into_inner()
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
      assert_eq!(
        Representation::parse(&NeighborDiscoveryOption::new_unchecked(&bytes)),
        Ok(Representation::SourceLinkLayerAddr(
          <crate::wire::RawHardwareAddress as ::core::convert::From<
            crate::wire::ethernet::Address,
          >>::from(addr)
        ))
      );
    }

    *{
      let [_explicit_part, ..] = &mut bytes;
      _explicit_part
    } = 0x02;

    {
      assert_eq!(
        Representation::parse(&NeighborDiscoveryOption::new_unchecked(&bytes)),
        Ok(Representation::TargetLinkLayerAddr(
          <crate::wire::RawHardwareAddress as ::core::convert::From<
            crate::wire::ethernet::Address,
          >>::from(addr)
        ))
      );
    }
  }

  #[test]
  fn test_repr_parse_prefix_info() {
    let repr = Representation::PrefixInformation(PrefixInformation {
      prefix_len: 64,
      flags: PrefixInfoFlags::ON_LINK | PrefixInfoFlags::ADDRCONF,
      valid_lifetime: Duration::from_secs(900),
      preferred_lifetime: Duration::from_secs(1000),
      prefix: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
    });
    assert_eq!(
      Representation::parse(&NeighborDiscoveryOption::new_unchecked(&PREFIX_OPT_BYTES)),
      Ok(repr)
    );
  }

  #[test]
  fn test_repr_emit_prefix_info() {
    let mut bytes = [0x2a; 32];
    let repr = Representation::PrefixInformation(PrefixInformation {
      prefix_len: 64,
      flags: PrefixInfoFlags::ON_LINK | PrefixInfoFlags::ADDRCONF,
      valid_lifetime: Duration::from_secs(900),
      preferred_lifetime: Duration::from_secs(1000),
      prefix: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
    });
    let mut opt = NeighborDiscoveryOption::new_unchecked(&mut bytes);
    repr.emit(&mut opt);
    assert_eq!(
      &opt.into_inner()[..],
      ::core::convert::AsRef::<[_]>::as_ref(&PREFIX_OPT_BYTES)
    );
  }

  #[test]
  fn test_repr_parse_mtu() {
    let bytes = [0x05, 0x01, 0x00, 0x00, 0x00, 0x00, 0x05, 0xdc];
    assert_eq!(
      Representation::parse(&NeighborDiscoveryOption::new_unchecked(&bytes)),
      Ok(Representation::Mtu(1500))
    );
  }
}
