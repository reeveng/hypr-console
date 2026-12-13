use super::{Error, Result};

use crate::network_byte_order::NetworkEndian;
use core::fmt;

enum_with_unknown! {
    /// IPv6 Extension Header Option Type
    pub enum Type(u8) {
        /// 1 byte of padding
        Pad1 = 0,
        /// Multiple bytes of padding
        PadN = 1,
        /// Router Alert
        RouterAlert = 5,
        /// RPL Option
        Rpl  = 0x63,
    }
}

impl fmt::Display for Type {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Type::Pad1 => write!(f, "Pad1"),
      Type::PadN => write!(f, "PadN"),
      Type::Rpl => write!(f, "RPL"),
      Type::RouterAlert => write!(f, "RouterAlert"),
      Type::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// A high-level representation of an IPv6 Router Alert Header Option.
    ///
    /// Router Alert options always contain exactly one `u16`; see [RFC 2711 § 2.1].
    ///
    /// [RFC 2711 § 2.1]: https://tools.ietf.org/html/rfc2711#section-2.1
    pub enum RouterAlert(u16) {
        MulticastListenerDiscovery = 0,
        Rsvp = 1,
        ActiveNetworks = 2,
    }
}

impl RouterAlert {
  /// Per [RFC 2711 § 2.1], Router Alert options always have 2 bytes of data.
  ///
  /// [RFC 2711 § 2.1]: https://tools.ietf.org/html/rfc2711#section-2.1
  pub const DATA_LEN: u8 = 2;
}

/// Action required when parsing the given IPv6 Extension
/// Header Option Type fails
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Hash)]
pub enum FailureType {
  /// Skip this option and continue processing the packet
  Skip = 0b00000000,
  /// Discard the containing packet
  Discard = 0b01000000,
  /// Discard the containing packet and notify the sender
  DiscardSendAll = 0b10000000,
  /// Discard the containing packet and only notify the sender
  /// if the sender is a unicast address
  DiscardSendUnicast = 0b11000000,
}

impl From<u8> for FailureType {
  fn from(value: u8) -> FailureType {
    match value & 0b11000000 {
      0b00000000 => FailureType::Skip,
      0b01000000 => FailureType::Discard,
      0b10000000 => FailureType::DiscardSendAll,
      0b11000000 => FailureType::DiscardSendUnicast,
      _ => unreachable!(),
    }
  }
}

impl From<FailureType> for u8 {
  fn from(value: FailureType) -> Self {
    match value {
      FailureType::Skip => 0b00000000,
      FailureType::Discard => 0b01000000,
      FailureType::DiscardSendAll => 0b10000000,
      FailureType::DiscardSendUnicast => 0b11000000,
    }
  }
}

impl fmt::Display for FailureType {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      FailureType::Skip => write!(f, "skip"),
      FailureType::Discard => write!(f, "discard"),
      FailureType::DiscardSendAll => write!(f, "discard and send error"),
      FailureType::DiscardSendUnicast => write!(f, "discard and send error if unicast"),
    }
  }
}

impl From<Type> for FailureType {
  fn from(other: Type) -> FailureType {
    let raw: u8 = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(other);
    Self::from(raw & 0b11000000u8)
  }
}

/// A read/write wrapper around an IPv6 Extension Header Option.
#[derive(Debug, PartialEq, Eq)]
pub struct InternetProtocolVersion6Option<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  #![allow(non_snake_case)]

  use crate::wire::field::*;

  pub const TYPE: usize = 0;

  pub const LENGTH: usize = 1;

  #[must_use]
  pub const fn DATA(length: u8) -> Field {
    2..length as usize + 2
  }
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6Option<T> {
  /// Create a raw octet buffer with an IPv6 Extension Header Option structure.
  #[must_use]
  pub const fn new_unchecked(buffer: T) -> InternetProtocolVersion6Option<T> {
    InternetProtocolVersion6Option { buffer }
  }

  /// Shorthand for a combination of [new_unchecked] and [check_len].
  ///
  /// [new_unchecked]: #method.new_unchecked
  /// [check_len]: #method.check_len
  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion6Option<T>> {
    let opt = Self::new_unchecked(buffer);
    opt.check_len()?;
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

    match { ::core::primitive::bool::then_some(len < field::LENGTH, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.option_type() == Type::Pad1, ()) } {
      ::core::option::Option::Some(()) => {
        return Ok(());
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(len == field::LENGTH, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    let df = field::DATA(data[field::LENGTH]);

    match { ::core::primitive::bool::then_some(len < df.end, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  /// Consume the internet_protocol_version_6 option, returning the underlying buffer.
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
  ///
  /// # Panics
  /// This function panics if this is an 1-byte padding option.
  #[inline]
  #[must_use]
  pub fn data_len(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::LENGTH]
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion6Option<&'a T> {
  /// Return the option data.
  ///
  /// # Panics
  /// This function panics if this is an 1-byte padding option.
  #[inline]
  #[must_use]
  pub fn data(&self) -> &'a [u8] {
    let len = self.data_len();
    let data = self.buffer.as_ref();
    &data[field::DATA(len)]
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6Option<T> {
  /// Set the option type.
  #[inline]
  pub fn set_option_type(&mut self, value: Type) {
    let data = self.buffer.as_mut();
    data[field::TYPE] = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(value);
  }

  /// Set the option data length.
  ///
  /// # Panics
  /// This function panics if this is an 1-byte padding option.
  #[inline]
  pub fn set_data_len(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::LENGTH] = value;
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> InternetProtocolVersion6Option<&mut T> {
  /// Return a mutable pointer to the option data.
  ///
  /// # Panics
  /// This function panics if this is an 1-byte padding option.
  #[inline]
  pub fn data_mut(&mut self) -> &mut [u8] {
    let len = self.data_len();
    let data = self.buffer.as_mut();
    &mut data[field::DATA(len)]
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion6Option<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match Representation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv6 Extension Option ({err})")?;
        Ok(())
      }
    }
  }
}

/// A high-level representation of an IPv6 Extension Header Option.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Representation<'a> {
  Pad1,
  PadN(u8),
  RouterAlert(RouterAlert),
  Unknown {
    type_: Type,
    length: u8,
    data: &'a [u8],
  },
}

impl<'a> Representation<'a> {
  /// Parse an IPv6 Extension Header Option and return a high-level representation.
  pub fn parse<T>(opt: &InternetProtocolVersion6Option<&'a T>) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    opt.check_len()?;

    match opt.option_type() {
      Type::Pad1 => Ok(Representation::Pad1),
      Type::PadN => Ok(Representation::PadN(opt.data_len())),
      Type::RouterAlert => {
        match { ::core::primitive::bool::then_some(opt.data_len() == RouterAlert::DATA_LEN, ()) }
        {
          ::core::option::Option::Some(()) => {
            let raw = NetworkEndian::read_u16(opt.data());
            Ok(Representation::RouterAlert(RouterAlert::from(raw)))
          }
          ::core::option::Option::None => Err(Error),
        }
      }
      Type::Rpl => Ok(Representation::Unknown {
        type_: Type::Rpl,
        length: opt.data_len(),
        data: opt.data(),
      }),

      unknown_type @ Type::Unknown(_) => Ok(Representation::Unknown {
        type_: unknown_type,
        length: opt.data_len(),
        data: opt.data(),
      }),
    }
  }

  /// Return the length of a header that will be emitted from this high-level representation.
  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    match *self {
      Representation::Pad1 => 1,
      Representation::PadN(length) => field::DATA(length).end,
      Representation::RouterAlert(_) => field::DATA(RouterAlert::DATA_LEN).end,
      Representation::Unknown { length, .. } => field::DATA(length).end,
    }
  }

  /// Emit a high-level representation into an IPv6 Extension Header Option.
  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    opt: &mut InternetProtocolVersion6Option<&'a mut T>,
  ) {
    match *self {
      Representation::Pad1 => opt.set_option_type(Type::Pad1),
      Representation::PadN(len) => {
        opt.set_option_type(Type::PadN);
        opt.set_data_len(len);

        for x in opt.data_mut().iter_mut() {
          *x = 0
        }
      }
      Representation::RouterAlert(router_alert) => {
        opt.set_option_type(Type::RouterAlert);
        opt.set_data_len(RouterAlert::DATA_LEN);
        NetworkEndian::write_u16(
          opt.data_mut(),
          <::core::primitive::u16 as ::core::convert::From<
            crate::wire::version_6_option::RouterAlert,
          >>::from(router_alert),
        );
      }
      Representation::Unknown {
        type_,
        length,
        data,
      } => {
        opt.set_option_type(type_);
        opt.set_data_len(length);
        opt.data_mut().copy_from_slice(
          &data[..<usize as ::core::convert::From<::core::primitive::u8>>::from(length)],
        );
      }
    }
  }
}

#[derive(Debug)]
enum OptionsPosition {
  Reading(usize),
  Finished,
  Failed,
}

/// An iterator for IPv6 options.
#[derive(Debug)]
pub struct InternetProtocolVersion6OptionsIterator<'a> {
  position: OptionsPosition,
  data: &'a [u8],
}

impl<'a> InternetProtocolVersion6OptionsIterator<'a> {
  /// Create a new `InternetProtocolVersion6OptionsIterator`, used to iterate over the
  /// options contained in a IPv6 Extension Header (e.g. the Hop-by-Hop
  /// header).
  #[must_use]
  pub fn new(data: &'a [u8]) -> InternetProtocolVersion6OptionsIterator<'a> {
    InternetProtocolVersion6OptionsIterator {
      position: OptionsPosition::Reading(0),
      data,
    }
  }
}

impl<'a> Iterator for InternetProtocolVersion6OptionsIterator<'a> {
  type Item = Result<Representation<'a>>;

  fn next(&mut self) -> Option<Self::Item> {
    let position = match self.position {
      OptionsPosition::Reading(position) => position,
      OptionsPosition::Finished | OptionsPosition::Failed => return None,
    };
    let bytes = match self.data.get(position..) {
      Some([]) | None => {
        self.position = OptionsPosition::Finished;
        return None;
      }
      Some(bytes) => bytes,
    };
    let option = InternetProtocolVersion6Option::new_checked(bytes)
      .and_then(|header| Representation::parse(&header));
    self.position = match &option {
      Ok(representation) => {
        OptionsPosition::Reading(position.saturating_add(representation.buffer_len()))
      }
      Err(_) => OptionsPosition::Failed,
    };
    Some(option)
  }
}

impl<'a> fmt::Display for Representation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "IPv6 Option ")?;

    match *self {
      Representation::Pad1 => write!(f, "{} ", Type::Pad1),
      Representation::PadN(len) => write!(f, "{} length={} ", Type::PadN, len),
      Representation::RouterAlert(alert) => write!(f, "{} value={:?}", Type::RouterAlert, alert),
      Representation::Unknown { type_, length, .. } => write!(f, "{type_} length={length} "),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static IPV6OPTION_BYTES_PAD1: [u8; 1] = [0x0];
  static IPV6OPTION_BYTES_PADN: [u8; 3] = [0x1, 0x1, 0x0];
  static IPV6OPTION_BYTES_UNKNOWN: [u8; 5] = [0xff, 0x3, 0x0, 0x0, 0x0];
  static IPV6OPTION_BYTES_ROUTER_ALERT_MLD: [u8; 4] = [0x05, 0x02, 0x00, 0x00];
  static IPV6OPTION_BYTES_ROUTER_ALERT_RSVP: [u8; 4] = [0x05, 0x02, 0x00, 0x01];
  static IPV6OPTION_BYTES_ROUTER_ALERT_ACTIVE_NETWORKS: [u8; 4] = [0x05, 0x02, 0x00, 0x02];
  static IPV6OPTION_BYTES_ROUTER_ALERT_UNKNOWN: [u8; 4] = [0x05, 0x02, 0xbe, 0xef];

  #[test]
  fn test_check_len() {
    let bytes = [0u8];

    assert_eq!(
      Err(Error),
      InternetProtocolVersion6Option::new_unchecked({
        let [_explicit_part @ .., _] = &bytes;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      })
      .check_len()
    );

    assert_eq!(
      Ok(()),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1).check_len()
    );

    assert_eq!(
      Err(Error),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN[..2]).check_len()
    );

    assert_eq!(
      Ok(()),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN).check_len()
    );

    assert_eq!(
      Err(Error),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_MLD[..3])
        .check_len()
    );

    assert_eq!(
      Ok(()),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_MLD)
        .check_len()
    );

    assert_eq!(
      Err(Error),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_UNKNOWN[..4]).check_len()
    );
    assert_eq!(
      Err(Error),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_UNKNOWN[..1]).check_len()
    );

    assert_eq!(
      Ok(()),
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_UNKNOWN).check_len()
    );
  }

  #[test]
  #[should_panic(expected = "index out of bounds")]
  fn test_data_len() {
    let opt = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    let _ = opt.data_len();
  }

  #[test]
  fn test_option_deconstruct() {
    let opt = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    assert_eq!(opt.option_type(), Type::Pad1);

    let bytes: [u8; 2] = [0x1, 0x0];
    let opt_2 = InternetProtocolVersion6Option::new_unchecked(&bytes);
    assert_eq!(opt_2.option_type(), Type::PadN);
    assert_eq!(opt_2.data_len(), 0);

    let opt_3 = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN);
    assert_eq!(opt_3.option_type(), Type::PadN);
    assert_eq!(opt_3.data_len(), 1);
    assert_eq!(opt_3.data(), &[0]);

    let bytes_2: [u8; 10] = [0x1, 0x7, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0xff];
    let opt_4 = InternetProtocolVersion6Option::new_unchecked(&bytes_2);
    assert_eq!(opt_4.option_type(), Type::PadN);
    assert_eq!(opt_4.data_len(), 7);
    assert_eq!(opt_4.data(), &[0, 0, 0, 0, 0, 0, 0]);

    let opt_5 = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_MLD);
    assert_eq!(opt_5.option_type(), Type::RouterAlert);
    assert_eq!(opt_5.data_len(), 2);
    assert_eq!(opt_5.data(), &[0, 0]);

    let bytes_3: [u8; 1] = [0xff];
    let opt_6 = InternetProtocolVersion6Option::new_unchecked(&bytes_3);
    assert_eq!(opt_6.option_type(), Type::Unknown(255));

    assert_eq!(
      InternetProtocolVersion6Option::new_checked(&bytes_3),
      Err(Error)
    );
  }

  #[test]
  fn test_option_parse() {
    let opt = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    let pad1 = Representation::parse(&opt).unwrap();
    assert_eq!(pad1, Representation::Pad1);
    assert_eq!(pad1.buffer_len(), 1);

    let opt_2 = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN);
    let padn = Representation::parse(&opt_2).unwrap();
    assert_eq!(padn, Representation::PadN(1));
    assert_eq!(padn.buffer_len(), 3);

    let opt_3 = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_MLD);
    let alert = Representation::parse(&opt_3).unwrap();
    assert_eq!(
      alert,
      Representation::RouterAlert(RouterAlert::MulticastListenerDiscovery)
    );
    assert_eq!(alert.buffer_len(), 4);

    let opt_4 =
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_RSVP);
    let alert_2 = Representation::parse(&opt_4).unwrap();
    assert_eq!(alert_2, Representation::RouterAlert(RouterAlert::Rsvp));
    assert_eq!(alert_2.buffer_len(), 4);

    let opt_5 = InternetProtocolVersion6Option::new_unchecked(
      &IPV6OPTION_BYTES_ROUTER_ALERT_ACTIVE_NETWORKS,
    );
    let alert_3 = Representation::parse(&opt_5).unwrap();
    assert_eq!(
      alert_3,
      Representation::RouterAlert(RouterAlert::ActiveNetworks)
    );
    assert_eq!(alert_3.buffer_len(), 4);

    let opt_6 =
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_UNKNOWN);
    let alert_4 = Representation::parse(&opt_6).unwrap();
    assert_eq!(
      alert_4,
      Representation::RouterAlert(RouterAlert::Unknown(0xbeef))
    );
    assert_eq!(alert_4.buffer_len(), 4);

    let opt_7 = InternetProtocolVersion6Option::new_unchecked(&[0x05, 0x03, 0x00, 0x00, 0x00]);
    let alert_5 = Representation::parse(&opt_7);
    assert_eq!(alert_5, Err(Error));

    let data = [0u8; 3];
    let opt_8 = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_UNKNOWN);
    let unknown = Representation::parse(&opt_8).unwrap();
    assert_eq!(
      unknown,
      Representation::Unknown {
        type_: Type::Unknown(255),
        length: 3,
        data: &data
      }
    );
  }

  #[test]
  fn test_option_emit() {
    let repr = Representation::Pad1;
    let mut bytes = [255u8; 1];
    let mut opt = InternetProtocolVersion6Option::new_unchecked(&mut bytes);
    repr.emit(&mut opt);
    assert_eq!(opt.into_inner(), &IPV6OPTION_BYTES_PAD1);

    let repr_2 = Representation::PadN(1);
    let mut bytes_2 = [255u8; 3];
    let mut opt_2 = InternetProtocolVersion6Option::new_unchecked(&mut bytes_2);
    repr_2.emit(&mut opt_2);
    assert_eq!(opt_2.into_inner(), &IPV6OPTION_BYTES_PADN);

    let repr_3 = Representation::RouterAlert(RouterAlert::MulticastListenerDiscovery);
    let mut bytes_3 = [255u8; 4];
    let mut opt_3 = InternetProtocolVersion6Option::new_unchecked(&mut bytes_3);
    repr_3.emit(&mut opt_3);
    assert_eq!(opt_3.into_inner(), &IPV6OPTION_BYTES_ROUTER_ALERT_MLD);

    let data = [0u8; 3];
    let repr_4 = Representation::Unknown {
      type_: Type::Unknown(255),
      length: 3,
      data: &data,
    };
    let mut bytes_4 = [254u8; 5];
    let mut opt_4 = InternetProtocolVersion6Option::new_unchecked(&mut bytes_4);
    repr_4.emit(&mut opt_4);
    assert_eq!(opt_4.into_inner(), &IPV6OPTION_BYTES_UNKNOWN);
  }

  #[test]
  fn test_failure_type() {
    let mut failure_type: FailureType =
      <crate::wire::version_6_option::FailureType as ::core::convert::From<
        crate::wire::version_6_option::Type,
      >>::from(Type::Pad1);
    assert_eq!(failure_type, FailureType::Skip);
    failure_type = <crate::wire::version_6_option::FailureType as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(Type::PadN);
    assert_eq!(failure_type, FailureType::Skip);
    failure_type = <crate::wire::version_6_option::FailureType as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(Type::RouterAlert);
    assert_eq!(failure_type, FailureType::Skip);
    failure_type = <crate::wire::version_6_option::FailureType as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(Type::Unknown(0b01000001));
    assert_eq!(failure_type, FailureType::Discard);
    failure_type = <crate::wire::version_6_option::FailureType as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(Type::Unknown(0b10100000));
    assert_eq!(failure_type, FailureType::DiscardSendAll);
    failure_type = <crate::wire::version_6_option::FailureType as ::core::convert::From<
      crate::wire::version_6_option::Type,
    >>::from(Type::Unknown(0b11000100));
    assert_eq!(failure_type, FailureType::DiscardSendUnicast);
  }

  #[test]
  fn test_options_iter() {
    let options = [
      0x00, 0x01, 0x01, 0x00, 0x01, 0x02, 0x00, 0x00, 0x01, 0x00, 0x00, 0x11, 0x00, 0x05, 0x02,
      0x00, 0x01, 0x01, 0x08, 0x00,
    ];

    let iterator = InternetProtocolVersion6OptionsIterator::new(&options);

    for (i, opt) in iterator.enumerate() {
      match (i, opt) {
        (0, Ok(Representation::Pad1)) => continue,
        (1, Ok(Representation::PadN(1))) => continue,
        (2, Ok(Representation::PadN(2))) => continue,
        (3, Ok(Representation::PadN(0))) => continue,
        (4, Ok(Representation::Pad1)) => continue,
        (
          5,
          Ok(Representation::Unknown {
            type_: Type::Unknown(0x11),
            length: 0,
            ..
          }),
        ) => continue,
        (6, Ok(Representation::RouterAlert(RouterAlert::Rsvp))) => continue,
        (7, Err(Error)) => continue,
        (i, res) => panic!("Unexpected option `{res:?}` at index {i}"),
      }
    }
  }
}
