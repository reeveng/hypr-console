use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetAddress, InternetProtocol};

/// A read/write wrapper around an User Datagram Protocol packet buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  #![allow(non_snake_case)]

  use crate::wire::field::*;

  pub const SRC_PORT: Field = 0..2;
  pub const DST_PORT: Field = 2..4;
  pub const LENGTH: Field = 4..6;
  pub const CHECKSUM: Field = 6..8;

  #[must_use]
  pub const fn PAYLOAD(length: u16) -> Field {
    CHECKSUM.end..(length as usize)
  }
}

pub const HEADER_LEN: usize = field::CHECKSUM.end;

#[allow(clippy::len_without_is_empty)]
impl<T: AsRef<[u8]>> Packet<T> {
  /// Imbue a raw octet buffer with UDP packet structure.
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

  /// Ensure that no accessor method will panic if called.
  /// Returns `Err(Error)` if the buffer is too short.
  /// Returns `Err(Error)` if the length field has a value smaller
  /// than the header length.
  ///
  /// The result of this check is invalidated by calling [set_len].
  ///
  /// [set_len]: #method.set_len
  pub fn check_len(&self) -> Result<()> {
    let buffer_len = self.buffer.as_ref().len();

    match { ::core::primitive::bool::then_some(buffer_len < HEADER_LEN, ()) } {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => {
        let field_len =
          <usize as ::core::convert::From<::core::primitive::u16>>::from(self.len());

        match {
          ::core::primitive::bool::then_some(buffer_len < field_len || field_len < HEADER_LEN, ())
        } {
          ::core::option::Option::Some(()) => Err(Error),
          ::core::option::Option::None => Ok(()),
        }
      }
    }
  }

  /// Consume the packet, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Return the source port field.
  #[inline]
  #[must_use]
  pub fn src_port(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::SRC_PORT])
  }

  /// Return the destination port field.
  #[inline]
  #[must_use]
  pub fn dst_port(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::DST_PORT])
  }

  /// Return the length field.
  #[inline]
  #[must_use]
  pub fn len(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::LENGTH])
  }

  /// Return the checksum field.
  #[inline]
  #[must_use]
  pub fn checksum(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::CHECKSUM])
  }

  /// Validate the partial packet checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_partial_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::UserDatagramProtocol,
      <u32 as ::core::convert::From<::core::primitive::u16>>::from(self.len()),
    ) == self.checksum()
  }

  /// Validate the packet checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_checksum(&self, src_addr: &InternetAddress, dst_addr: &InternetAddress) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    match { ::core::primitive::bool::then_some(self.checksum() == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();
    checksum::combine(&[
      checksum::pseudo_header(
        src_addr,
        dst_addr,
        InternetProtocol::UserDatagramProtocol,
        <u32 as ::core::convert::From<::core::primitive::u16>>::from(self.len()),
      ),
      checksum::data(
        &data[..<usize as ::core::convert::From<::core::primitive::u16>>::from(self.len())],
      ),
    ]) == !0
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> Packet<&'a T> {
  /// Return a pointer to the payload.
  #[inline]
  #[must_use]
  pub fn payload(&self) -> &'a [u8] {
    let length = self.len();
    let data = self.buffer.as_ref();
    &data[field::PAYLOAD(length)]
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the source port field.
  #[inline]
  pub fn set_src_port(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::SRC_PORT], value)
  }

  /// Set the destination port field.
  #[inline]
  pub fn set_dst_port(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::DST_PORT], value)
  }

  /// Set the length field.
  #[inline]
  pub fn set_len(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::LENGTH], value)
  }

  /// Set the checksum field.
  #[inline]
  pub fn set_checksum(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::CHECKSUM], value)
  }

  /// Compute and fill in the header checksum.
  ///
  /// # Panics
  /// This function panics unless `src_addr` and `dst_addr` belong to the same family,
  /// and that family is IPv4 or IPv6.
  pub fn fill_checksum(&mut self, src_addr: &InternetAddress, dst_addr: &InternetAddress) {
    self.set_checksum(0);
    let checksum = {
      let data = self.buffer.as_ref();
      !checksum::combine(&[
        checksum::pseudo_header(
          src_addr,
          dst_addr,
          InternetProtocol::UserDatagramProtocol,
          <u32 as ::core::convert::From<::core::primitive::u16>>::from(self.len()),
        ),
        checksum::data(
          &data[..<usize as ::core::convert::From<::core::primitive::u16>>::from(self.len())],
        ),
      ])
    };

    self.set_checksum(match checksum {
      0 => 0xffff,
      _ => checksum,
    })
  }

  /// Return a mutable pointer to the payload.
  #[inline]
  pub fn payload_mut(&mut self) -> &mut [u8] {
    let length = self.len();
    let data = self.buffer.as_mut();
    &mut data[field::PAYLOAD(length)]
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

/// A high-level representation of an User Datagram Protocol packet.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Representation {
  pub src_port: u16,
  pub dst_port: u16,
}

impl Representation {
  /// Parse an User Datagram Protocol packet and return a high-level representation.
  pub fn parse<T>(
    packet: &Packet<&T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<Representation>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    match { ::core::primitive::bool::then_some(packet.dst_port() == 0, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match {
      ::core::primitive::bool::then_some(
        checksum_caps.user_datagram_protocol.rx() && !packet.verify_checksum(src_addr, dst_addr),
        (),
      )
    } {
      ::core::option::Option::Some(()) => match (src_addr, dst_addr) {
        (
          &InternetAddress::InternetProtocolVersion4(_),
          &InternetAddress::InternetProtocolVersion4(_),
        ) if packet.checksum() == 0 => (),
        _ => return Err(Error),
      },
      ::core::option::Option::None => {}
    }

    Ok(Representation {
      src_port: packet.src_port(),
      dst_port: packet.dst_port(),
    })
  }

  /// Return the length of the packet header that will be emitted from this high-level representation.
  #[must_use]
  pub const fn header_len(&self) -> usize {
    HEADER_LEN
  }

  /// Emit a high-level representation into an User Datagram Protocol packet.
  pub fn emit<T>(
    &self,
    packet: &mut Packet<&mut T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    payload_len: usize,
    emit_payload: impl FnOnce(&mut [u8]),
    checksum_caps: &ChecksumCapabilities,
  ) where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    packet.set_src_port(self.src_port);
    packet.set_dst_port(self.dst_port);
    packet.set_len((HEADER_LEN + payload_len) as u16);
    emit_payload(packet.payload_mut());

    match { ::core::primitive::bool::then_some(checksum_caps.user_datagram_protocol.tx(), ()) } {
      ::core::option::Option::Some(()) => packet.fill_checksum(src_addr, dst_addr),
      ::core::option::Option::None => {
        packet.set_checksum(0);
      }
    }
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(
      f,
      "UDP src={} dst={} len={}",
      self.src_port(),
      self.dst_port(),
      self.payload().len()
    )
  }
}

impl fmt::Display for Representation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "UDP src={} dst={}", self.src_port, self.dst_port)
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match Packet::new_checked(buffer) {
      Err(err) => write!(f, "{indent}({err})"),
      Ok(packet) => write!(f, "{indent}{packet}"),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::InternetProtocolVersion4Address;

  const SRC_ADDR: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(192, 168, 1, 1);
  const DST_ADDR: InternetProtocolVersion4Address =
    InternetProtocolVersion4Address::new(192, 168, 1, 2);

  static PACKET_BYTES: [u8; 12] = [
    0xbf, 0x00, 0x00, 0x35, 0x00, 0x0c, 0x12, 0x4d, 0xaa, 0x00, 0x00, 0xff,
  ];

  static NO_CHECKSUM_PACKET: [u8; 12] = [
    0xbf, 0x00, 0x00, 0x35, 0x00, 0x0c, 0x00, 0x00, 0xaa, 0x00, 0x00, 0xff,
  ];

  static PAYLOAD_BYTES: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  #[test]
  fn test_deconstruct() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES));
    assert_eq!(packet.src_port(), 48896);
    assert_eq!(packet.dst_port(), 53);
    assert_eq!(packet.len(), 12);
    assert_eq!(packet.checksum(), 0x124d);
    assert_eq!(
      packet.payload(),
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
    assert!(packet.verify_checksum(&SRC_ADDR.into(), &DST_ADDR.into()));
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 12];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_src_port(48896);
    packet.set_dst_port(53);
    packet.set_len(12);
    packet.set_checksum(0xffff);
    packet
      .payload_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES));
    packet.fill_checksum(&SRC_ADDR.into(), &DST_ADDR.into());
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_impossible_len() {
    let mut bytes = vec![0; 12];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_len(4);
    assert_eq!(packet.check_len(), Err(Error));
  }

  #[test]
  fn test_zero_checksum() {
    let mut bytes = vec![0; 8];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_src_port(1);
    packet.set_dst_port(31881);
    packet.set_len(8);
    packet.fill_checksum(&SRC_ADDR.into(), &DST_ADDR.into());
    assert_eq!(packet.checksum(), 0xffff);
  }

  #[test]
  fn test_no_checksum() {
    let mut bytes = vec![0; 8];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_src_port(1);
    packet.set_dst_port(31881);
    packet.set_len(8);
    packet.set_checksum(0);
    assert!(packet.verify_checksum(&SRC_ADDR.into(), &DST_ADDR.into()));
  }

  #[must_use]
  fn packet_repr() -> Representation {
    Representation {
      src_port: 48896,
      dst_port: 53,
    }
  }

  #[test]
  fn test_parse() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES));
    let repr = Representation::parse(
      &packet,
      &SRC_ADDR.into(),
      &DST_ADDR.into(),
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(repr, packet_repr());
  }

  #[test]
  fn test_emit() {
    let repr = packet_repr();
    let mut bytes = vec![0xa5; repr.header_len() + PAYLOAD_BYTES.len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(
      &mut packet,
      &SRC_ADDR.into(),
      &DST_ADDR.into(),
      PAYLOAD_BYTES.len(),
      |payload| payload.copy_from_slice(&PAYLOAD_BYTES),
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_checksum_omitted() {
    let packet =
      Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&NO_CHECKSUM_PACKET));
    let repr = Representation::parse(
      &packet,
      &SRC_ADDR.into(),
      &DST_ADDR.into(),
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(repr, packet_repr());
  }
}
