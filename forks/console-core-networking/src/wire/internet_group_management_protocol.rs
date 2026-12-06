use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::time::Duration;
use crate::wire::internet_protocol::checksum;

use crate::wire::InternetProtocolVersion4Address;

enum_with_unknown! {
    /// Internet Group Management Protocol v1/v2 message version/type.
    pub enum Message(u8) {
        /// Membership Query
        MembershipQuery = 0x11,
        /// Version 2 Membership Report
        MembershipReportV2 = 0x16,
        /// Leave Group
        LeaveGroup = 0x17,
        /// Version 1 Membership Report
        MembershipReportV1 = 0x12
    }
}

/// A read/write wrapper around an Internet Group Management Protocol v1/v2 packet buffer.
#[derive(Debug)]
pub struct Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: usize = 0;
  pub const MAX_RESP_CODE: usize = 1;
  pub const CHECKSUM: Field = 2..4;
  pub const GROUP_ADDRESS: Field = 4..8;
}

impl fmt::Display for Message {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Message::MembershipQuery => write!(f, "membership query"),
      Message::MembershipReportV2 => write!(f, "version 2 membership report"),
      Message::LeaveGroup => write!(f, "leave group"),
      Message::MembershipReportV1 => write!(f, "version 1 membership report"),
      Message::Unknown(id) => write!(f, "{id}"),
    }
  }
}

/// Internet Group Management Protocol v1/v2 defined in [RFC 2236].
///
/// [RFC 2236]: https://tools.ietf.org/html/rfc2236
impl<T: AsRef<[u8]>> Packet<T> {
  /// Imbue a raw octet buffer with IGMPv2 packet structure.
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
  pub fn check_len(&self) -> Result<()> {
    let len = self.buffer.as_ref().len();

    match { ::core::primitive::bool::then_some(len < field::GROUP_ADDRESS.end, ()) } {
      ::core::option::Option::Some(()) => Err(Error),
      ::core::option::Option::None => Ok(()),
    }
  }

  /// Consume the packet, returning the underlying buffer.
  #[must_use]
  pub fn into_inner(self) -> T {
    self.buffer
  }

  /// Return the message type field.
  #[inline]
  #[must_use]
  pub fn msg_type(&self) -> Message {
    let data = self.buffer.as_ref();
    Message::from(data[field::TYPE])
  }

  /// Return the maximum response time, using the encoding specified in
  /// [RFC 3376]: 4.1.1. Max Resp Code.
  ///
  /// [RFC 3376]: https://tools.ietf.org/html/rfc3376
  #[inline]
  #[must_use]
  pub fn max_resp_code(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::MAX_RESP_CODE]
  }

  /// Return the checksum field.
  #[inline]
  #[must_use]
  pub fn checksum(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::CHECKSUM])
  }

  /// Return the source address field.
  #[inline]
  #[must_use]
  pub fn group_addr(&self) -> InternetProtocolVersion4Address {
    let data = self.buffer.as_ref();
    InternetProtocolVersion4Address::from_octets(data[field::GROUP_ADDRESS].try_into().unwrap())
  }

  /// Validate the header checksum.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_checksum(&self) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();
    checksum::data(data) == !0
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the message type field.
  #[inline]
  pub fn set_msg_type(&mut self, value: Message) {
    let data = self.buffer.as_mut();
    data[field::TYPE] = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::internet_group_management_protocol::Message,
    >>::from(value)
  }

  /// Set the maximum response time, using the encoding specified in
  /// [RFC 3376]: 4.1.1. Max Resp Code.
  #[inline]
  pub fn set_max_resp_code(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::MAX_RESP_CODE] = value;
  }

  /// Set the checksum field.
  #[inline]
  pub fn set_checksum(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::CHECKSUM], value)
  }

  /// Set the group address field
  #[inline]
  pub fn set_group_address(&mut self, addr: InternetProtocolVersion4Address) {
    let data = self.buffer.as_mut();
    data[field::GROUP_ADDRESS].copy_from_slice(&addr.octets());
  }

  /// Compute and fill in the header checksum.
  pub fn fill_checksum(&mut self) {
    self.set_checksum(0);
    let checksum = {
      let data = self.buffer.as_ref();
      !checksum::data(data)
    };
    self.set_checksum(checksum)
  }
}

/// A high-level representation of an Internet Group Management Protocol v1/v2 header.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Representation {
  MembershipQuery {
    max_resp_time: Duration,
    group_addr: InternetProtocolVersion4Address,
    version: InternetGroupManagementProtocolVersion,
  },
  MembershipReport {
    group_addr: InternetProtocolVersion4Address,
    version: InternetGroupManagementProtocolVersion,
  },
  LeaveGroup {
    group_addr: InternetProtocolVersion4Address,
  },
}

/// Type of IGMP membership report version
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum InternetGroupManagementProtocolVersion {
  /// IGMPv1
  Version1,
  /// IGMPv2
  Version2,
}

impl Representation {
  /// Parse an Internet Group Management Protocol v1/v2 packet and return
  /// a high-level representation.
  pub fn parse<T>(packet: &Packet<&T>) -> Result<Representation>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    let addr = packet.group_addr();

    match {
      ::core::primitive::bool::then_some(!addr.is_unspecified() && !addr.is_multicast(), ())
    } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match packet.msg_type() {
      Message::MembershipQuery => {
        let max_resp_time = max_resp_code_to_duration(packet.max_resp_code());

        let version =
          match { ::core::primitive::bool::then_some(packet.max_resp_code() == 0, ()) } {
            ::core::option::Option::Some(()) => InternetGroupManagementProtocolVersion::Version1,
            ::core::option::Option::None => InternetGroupManagementProtocolVersion::Version2,
          };
        Ok(Representation::MembershipQuery {
          max_resp_time,
          group_addr: addr,
          version,
        })
      }
      Message::MembershipReportV2 => Ok(Representation::MembershipReport {
        group_addr: packet.group_addr(),
        version: InternetGroupManagementProtocolVersion::Version2,
      }),
      Message::LeaveGroup => Ok(Representation::LeaveGroup {
        group_addr: packet.group_addr(),
      }),
      Message::MembershipReportV1 => Ok(Representation::MembershipReport {
        group_addr: packet.group_addr(),
        version: InternetGroupManagementProtocolVersion::Version1,
      }),
      _ => Err(Error),
    }
  }

  /// Return the length of a packet that will be emitted from this high-level representation.
  #[must_use]
  pub const fn buffer_len(&self) -> usize {
    field::GROUP_ADDRESS.end
  }

  /// Emit a high-level representation into an Internet Group Management Protocol v2 packet.
  pub fn emit<T>(&self, packet: &mut Packet<&mut T>)
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match *self {
      Representation::MembershipQuery {
        max_resp_time,
        group_addr,
        version,
      } => {
        packet.set_msg_type(Message::MembershipQuery);

        match version {
          InternetGroupManagementProtocolVersion::Version1 => packet.set_max_resp_code(0),
          InternetGroupManagementProtocolVersion::Version2 => {
            packet.set_max_resp_code(duration_to_max_resp_code(max_resp_time))
          }
        }

        packet.set_group_address(group_addr);
      }
      Representation::MembershipReport {
        group_addr,
        version,
      } => {
        match version {
          InternetGroupManagementProtocolVersion::Version1 => {
            packet.set_msg_type(Message::MembershipReportV1)
          }
          InternetGroupManagementProtocolVersion::Version2 => {
            packet.set_msg_type(Message::MembershipReportV2)
          }
        };

        packet.set_max_resp_code(0);
        packet.set_group_address(group_addr);
      }
      Representation::LeaveGroup { group_addr } => {
        packet.set_msg_type(Message::LeaveGroup);
        packet.set_group_address(group_addr);
      }
    }

    packet.fill_checksum()
  }
}

#[must_use]
fn max_resp_code_to_duration(value: u8) -> Duration {
  let value_2: u64 =
    <::core::primitive::u64 as ::core::convert::From<::core::primitive::u8>>::from(value);
  let decisecs = match {
    let _explicit_ordering = ::core::cmp::Ord::cmp(
      &::core::convert::identity(value_2),
      &::core::convert::identity(128),
    );
    _explicit_ordering
  } {
    ::core::cmp::Ordering::Less => value_2,
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {
      let mant = value_2 & 0xF;
      let exp = ::core::primitive::u64::wrapping_shr(value_2, 4_u32) & 0x7;
      (mant | 0x10) << ::core::primitive::u64::wrapping_add(exp, 3)
    }
  };
  Duration::from_millis(decisecs * 100)
}

#[must_use]
const fn duration_to_max_resp_code(duration: Duration) -> u8 {
  let decisecs = duration.total_millis() / 100;

  if decisecs < 128 {
    decisecs as u8
  } else if decisecs < 31744 {
    let mut mant = decisecs >> 3;
    let mut exp = 0u8;

    while mant > 0x1F && exp < 0x8 {
      mant >>= 1;
      exp += 1;
    }

    0x80 | (exp << 4) | (mant as u8 & 0xF)
  } else {
    0xFF
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match Representation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => write!(f, "IGMP ({err})"),
    }
  }
}

impl fmt::Display for Representation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Representation::MembershipQuery {
        max_resp_time,
        group_addr,
        version,
      } => write!(
        f,
        "IGMP membership query max_resp_time={max_resp_time} group_addr={group_addr} version={version:?}"
      ),
      Representation::MembershipReport {
        group_addr,
        version,
      } => write!(
        f,
        "IGMP membership report group_addr={group_addr} version={version:?}"
      ),
      Representation::LeaveGroup { group_addr } => {
        write!(f, "IGMP leave group group_addr={group_addr})")
      }
    }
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
      Err(err) => writeln!(f, "{indent}({err})"),
      Ok(packet) => writeln!(f, "{indent}{packet}"),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static LEAVE_PACKET_BYTES: [u8; 8] = [0x17, 0x00, 0x02, 0x69, 0xe0, 0x00, 0x06, 0x96];
  static REPORT_PACKET_BYTES: [u8; 8] = [0x16, 0x00, 0x08, 0xda, 0xe1, 0x00, 0x00, 0x25];

  #[test]
  fn test_leave_group_deconstruct() {
    let packet =
      Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&LEAVE_PACKET_BYTES));
    assert_eq!(packet.msg_type(), Message::LeaveGroup);
    assert_eq!(packet.max_resp_code(), 0);
    assert_eq!(packet.checksum(), 0x269);
    assert_eq!(
      packet.group_addr(),
      InternetProtocolVersion4Address::from_octets([224, 0, 6, 150])
    );
    assert!(packet.verify_checksum());
  }

  #[test]
  fn test_report_deconstruct() {
    let packet =
      Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES));
    assert_eq!(packet.msg_type(), Message::MembershipReportV2);
    assert_eq!(packet.max_resp_code(), 0);
    assert_eq!(packet.checksum(), 0x08da);
    assert_eq!(
      packet.group_addr(),
      InternetProtocolVersion4Address::from_octets([225, 0, 0, 37])
    );
    assert!(packet.verify_checksum());
  }

  #[test]
  fn test_leave_construct() {
    let mut bytes = vec![0xa5; 8];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::LeaveGroup);
    packet.set_max_resp_code(0);
    packet.set_group_address(InternetProtocolVersion4Address::from_octets([
      224, 0, 6, 150,
    ]));
    packet.fill_checksum();
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&LEAVE_PACKET_BYTES)
    );
  }

  #[test]
  fn test_report_construct() {
    let mut bytes = vec![0xa5; 8];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::MembershipReportV2);
    packet.set_max_resp_code(0);
    packet.set_group_address(InternetProtocolVersion4Address::from_octets([
      225, 0, 0, 37,
    ]));
    packet.fill_checksum();
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES)
    );
  }

  #[test]
  fn max_resp_time_to_duration_and_back() {
    for i in 0..256usize {
      let time1 = i as u8;
      let duration = max_resp_code_to_duration(time1);
      let time2 = duration_to_max_resp_code(duration);
      assert!(time1 == time2);
    }
  }

  #[test]
  fn duration_to_max_resp_time_max() {
    for duration in 31744..65536 {
      let time = duration_to_max_resp_code(Duration::from_millis(
        ::core::primitive::u64::wrapping_mul(duration, 100),
      ));
      assert_eq!(time, 0xFF);
    }
  }
}
