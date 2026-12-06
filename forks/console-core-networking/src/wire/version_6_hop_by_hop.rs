use super::{
  Error, InternetProtocolVersion6Option, InternetProtocolVersion6OptionRepresentation,
  InternetProtocolVersion6OptionsIterator, Result,
};
use crate::capacity;
use crate::wire::version_6_option::RouterAlert;
use console_core_fixed_capacity_vectors::FixedVec;

/// A read/write wrapper around an IPv6 Hop-by-Hop Header buffer.
pub struct Header<T: AsRef<[u8]>> {
  buffer: T,
}

impl<T: AsRef<[u8]>> Header<T> {
  /// Create a raw octet buffer with an IPv6 Hop-by-Hop Header structure.
  #[must_use]
  pub const fn new_unchecked(buffer: T) -> Self {
    Header { buffer }
  }

  /// Shorthand for a combination of [new_unchecked] and [check_len].
  ///
  /// [new_unchecked]: #method.new_unchecked
  /// [check_len]: #method.check_len
  pub fn new_checked(buffer: T) -> Result<Self> {
    let header = Self::new_unchecked(buffer);
    header.check_len()?;
    Ok(header)
  }

  /// Ensure that no accessor method will panic if called.
  /// Returns `Err(Error)` if the buffer is too short.
  ///
  /// The result of this check is invalidated by calling [set_header_len].
  ///
  /// [set_header_len]: #method.set_header_len
  pub fn check_len(&self) -> Result<()> {
    match { ::core::primitive::bool::then_some(self.buffer.as_ref().is_empty(), ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    Ok(())
  }

  /// Consume the header, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> Header<&'a T> {
  /// Return the options of the IPv6 Hop-by-Hop header.
  #[must_use]
  pub fn options(&self) -> &'a [u8] {
    self.buffer.as_ref()
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> Header<&mut T> {
  /// Return a mutable pointer to the options of the IPv6 Hop-by-Hop header.
  pub fn options_mut(&mut self) -> &mut [u8] {
    self.buffer.as_mut()
  }
}

/// A high-level representation of an IPv6 Hop-by-Hop Header.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Representation<'a> {
  pub options: FixedVec<
    InternetProtocolVersion6OptionRepresentation<'a>,
    { capacity::VERSION_6_HOP_BY_HOP_OPTION_CAPACITY },
  >,
}

impl<'a> Representation<'a> {
  /// Parse an IPv6 Hop-by-Hop Header and return a high-level representation.
  pub fn parse<T>(header: &'a Header<&'a T>) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    header.check_len()?;

    let mut options = FixedVec::new();

    let iter = InternetProtocolVersion6OptionsIterator::new(header.options());

    for option in iter {
      let option = option?;

      {
        match options.try_push(option) {
          Err(e) => {
            net_trace!("error when parsing hop-by-hop options: {}", e);
            break;
          }
          ::core::result::Result::Ok(_) => {}
        };
      }
    }

    Ok(Self { options })
  }

  /// Return the length, in bytes, of a header that will be emitted from this high-level
  /// representation.
  #[must_use]
  pub fn buffer_len(&self) -> usize {
    self.options.iter().map(|o| o.buffer_len()).sum()
  }

  /// Emit a high-level representation into an IPv6 Hop-by-Hop Header.
  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(&self, header: &mut Header<&mut T>) {
    let mut buffer = header.options_mut();

    for opt in &self.options {
      opt.emit(&mut InternetProtocolVersion6Option::new_unchecked(
        &mut buffer[..opt.buffer_len()],
      ));
      buffer = &mut buffer[opt.buffer_len()..];
    }
  }

  /// The hop-by-hop header containing a MLDv2 router alert option
  #[must_use]
  pub fn mldv2_router_alert() -> Self {
    let mut options = FixedVec::new();
    options
      .try_push(InternetProtocolVersion6OptionRepresentation::RouterAlert(
        RouterAlert::MulticastListenerDiscovery,
      ))
      .unwrap();
    Self { options }
  }

  /// Append a PadN option to the vector of hop-by-hop options
  pub fn push_padn_option(&mut self, n: u8) {
    self
      .options
      .try_push(InternetProtocolVersion6OptionRepresentation::PadN(n))
      .unwrap();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::wire::Error;

  static REPR_PACKET_PAD4: [u8; 6] = [0x1, 0x4, 0x0, 0x0, 0x0, 0x0];

  static REPR_PACKET_PAD12: [u8; 14] = [
    0x1, 0x0C, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
  ];

  #[test]
  fn test_check_len() {
    assert_eq!(
      Err(Error),
      Header::new_unchecked(&REPR_PACKET_PAD4[..0]).check_len()
    );

    assert_eq!(Ok(()), Header::new_unchecked(&REPR_PACKET_PAD4).check_len());

    assert_eq!(
      Ok(()),
      Header::new_unchecked(&REPR_PACKET_PAD12).check_len()
    );
  }

  #[test]
  fn test_repr_parse_valid() {
    let header = Header::new_unchecked(&REPR_PACKET_PAD4);
    let repr = Representation::parse(&header).unwrap();

    let mut options = FixedVec::new();
    options
      .try_push(InternetProtocolVersion6OptionRepresentation::PadN(4))
      .unwrap();
    assert_eq!(repr, Representation { options });

    let header_2 = Header::new_unchecked(&REPR_PACKET_PAD12);
    let repr_2 = Representation::parse(&header_2).unwrap();

    let mut options_2 = FixedVec::new();
    options_2
      .try_push(InternetProtocolVersion6OptionRepresentation::PadN(12))
      .unwrap();
    assert_eq!(repr_2, Representation { options: options_2 });
  }

  #[test]
  fn test_repr_emit() {
    let mut options = FixedVec::new();
    options
      .try_push(InternetProtocolVersion6OptionRepresentation::PadN(4))
      .unwrap();
    let repr = Representation { options };

    let mut bytes = [0u8; 6];
    let mut header = Header::new_unchecked(&mut bytes);
    repr.emit(&mut header);

    assert_eq!(
      header.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_PAD4)
    );

    let mut options_2 = FixedVec::new();
    options_2
      .try_push(InternetProtocolVersion6OptionRepresentation::PadN(12))
      .unwrap();
    let repr_2 = Representation { options: options_2 };

    let mut bytes_2 = [0u8; 14];
    let mut header_2 = Header::new_unchecked(&mut bytes_2);
    repr_2.emit(&mut header_2);

    assert_eq!(
      header_2.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_PAD12)
    );
  }
}
