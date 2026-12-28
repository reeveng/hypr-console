use crate::network_byte_order::NetworkEndian;
use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::WithinLimitsAdd;
use core::fmt;

use super::{Error, Result};
use crate::time::Duration;
use crate::wire::internet_protocol::checksum;

use crate::wire::InternetProtocolVersion4Address;

enum_with_unknown! {
    pub enum Message(u8) {
        MembershipQuery = 0x11,
        MembershipReportV2 = 0x16,
        LeaveGroup = 0x17,
        MembershipReportV1 = 0x12
    }
}

#[derive(Debug)]
pub struct InternetGroupManagementProtocolPacket<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: u32 = 0;
  pub const MAX_RESP_CODE: u32 = 1;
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

impl<T: AsRef<[u8]>> InternetGroupManagementProtocolPacket<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetGroupManagementProtocolPacket<T>, console_core_never::Never>
  {
    Ok(InternetGroupManagementProtocolPacket { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetGroupManagementProtocolPacket<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  pub fn check_len(&self) -> Result<()> {
    let len = {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
      length
    };

    match crate::explicit_answers::Flag::from(len < field::GROUP_ADDRESS.end) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn msg_type(&self) -> core::result::Result<Message, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(Message::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::TYPE);
      byte
    }))
  }

  #[inline]
  pub fn max_resp_code(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::MAX_RESP_CODE)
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
  pub fn group_addr(
    &self,
  ) -> core::result::Result<InternetProtocolVersion4Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion4Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::GROUP_ADDRESS);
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

    Ok(crate::explicit_answers::ChecksumValidity::from(
      {
        let Ok(explicit_value) = checksum::data(data);
        explicit_value
      } == !0,
    ))
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetGroupManagementProtocolPacket<T> {
  #[inline]
  pub fn set_msg_type(
    &mut self,
    value: Message,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
          crate::wire::internet_group_management_protocol::Message,
        >>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::TYPE, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_max_resp_code(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::MAX_RESP_CODE, octet);
      };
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
  pub fn set_group_address(
    &mut self,
    addr: InternetProtocolVersion4Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::GROUP_ADDRESS);
          part
        },
        &addr.octets(),
      );
    };

    Ok(())
  }

  pub fn fill_checksum(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_checksum(0);
      let checksum = {
        let data = self.buffer.as_ref();
        !{
          let Ok(explicit_value) = checksum::data(data);
          explicit_value
        }
      };
      let Ok(set_checksum) = self.set_checksum(checksum);

      set_checksum
    };

    Ok(())
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum InternetGroupManagementProtocolRepresentation {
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

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum InternetGroupManagementProtocolVersion {
  Version1,
  Version2,
}

impl InternetGroupManagementProtocolRepresentation {
  pub fn parse<T>(
    packet: &InternetGroupManagementProtocolPacket<&T>,
  ) -> Result<InternetGroupManagementProtocolRepresentation>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    let Ok(addr) = packet.group_addr();

    let flag = match crate::explicit_answers::Flag::from(!addr.is_unspecified()) {
      crate::explicit_answers::Flag::Set => {
        crate::explicit_answers::Flag::from(!addr.is_multicast())
      }
      crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
    };

    match flag {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(msg_type) = packet.msg_type();

    match msg_type {
      Message::MembershipQuery => {
        let Ok(max_resp_code) = packet.max_resp_code();
        let Ok(max_resp_time) = max_resp_code_to_duration(max_resp_code);

        let version = {
          let Ok(packet_max_resp_code) = packet.max_resp_code();

          match packet_max_resp_code {
            0 => InternetGroupManagementProtocolVersion::Version1,
            1.. => InternetGroupManagementProtocolVersion::Version2,
          }
        };
        Ok(
          InternetGroupManagementProtocolRepresentation::MembershipQuery {
            max_resp_time,
            group_addr: addr,
            version,
          },
        )
      }
      Message::MembershipReportV2 => {
        let Ok(group_addr) = packet.group_addr();

        Ok(
          InternetGroupManagementProtocolRepresentation::MembershipReport {
            group_addr,
            version: InternetGroupManagementProtocolVersion::Version2,
          },
        )
      }
      Message::LeaveGroup => {
        let Ok(group_addr) = packet.group_addr();

        Ok(InternetGroupManagementProtocolRepresentation::LeaveGroup { group_addr })
      }
      Message::MembershipReportV1 => {
        let Ok(group_addr) = packet.group_addr();

        Ok(
          InternetGroupManagementProtocolRepresentation::MembershipReport {
            group_addr,
            version: InternetGroupManagementProtocolVersion::Version1,
          },
        )
      }
      Message::Unknown(_) => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::GROUP_ADDRESS.end)
  }

  pub fn emit<T>(
    &self,
    packet: &mut InternetGroupManagementProtocolPacket<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    {
      match *self {
        InternetGroupManagementProtocolRepresentation::MembershipQuery {
          max_resp_time,
          group_addr,
          version,
        } => {
          let Ok(()) = packet.set_msg_type(Message::MembershipQuery);

          let Ok(()) = Self::emit_membership_query(packet, max_resp_time, version);

          let Ok(()) = packet.set_group_address(group_addr);
        }
        InternetGroupManagementProtocolRepresentation::MembershipReport {
          group_addr,
          version,
        } => {
          match version {
            InternetGroupManagementProtocolVersion::Version1 => {
              let Ok(set_msg_type) = packet.set_msg_type(Message::MembershipReportV1);

              set_msg_type
            }
            InternetGroupManagementProtocolVersion::Version2 => {
              let Ok(set_msg_type) = packet.set_msg_type(Message::MembershipReportV2);

              set_msg_type
            }
          };

          let Ok(()) = packet.set_max_resp_code(0);
          let Ok(()) = packet.set_group_address(group_addr);
        }
        InternetGroupManagementProtocolRepresentation::LeaveGroup { group_addr } => {
          let Ok(()) = packet.set_msg_type(Message::LeaveGroup);
          let Ok(()) = packet.set_group_address(group_addr);
        }
      }

      let Ok(fill_checksum) = packet.fill_checksum();

      fill_checksum
    };

    Ok(())
  }

  fn emit_membership_query<T>(
    packet: &mut InternetGroupManagementProtocolPacket<&mut T>,
    max_resp_time: Duration,
    version: InternetGroupManagementProtocolVersion,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    match version {
      InternetGroupManagementProtocolVersion::Version1 => {
        let Ok(set_max_resp_code) = packet.set_max_resp_code(0);

        set_max_resp_code
      }
      InternetGroupManagementProtocolVersion::Version2 => {
        let Ok(code) = duration_to_max_resp_code(max_resp_time);
        let Ok(set_max_resp_code) = packet.set_max_resp_code(code);

        set_max_resp_code
      }
    }

    Ok(())
  }
}

fn max_resp_code_to_duration(
  value: u8,
) -> core::result::Result<Duration, console_core_never::Never> {
  let value_2: u64 = u64::from(value);
  let decisecs = {
    let match_value = {
      ::core::cmp::Ord::cmp(
        &::core::convert::identity(value_2),
        &::core::convert::identity(128),
      )
    };

    match match_value {
      core::cmp::Ordering::Less => value_2,
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        let mant = value_2 & 0xF;
        let exp = u64::wrapping_shr(value_2, 4_u32) & 0x7;
        (mant | 0x10).wrapping_shl({
          let Ok(shift) =
            console_core_number_conversion::fitted::<_, u32>(exp.within_limits_add(3));
          shift
        })
      }
    }
  };
  let Ok(duration) = Duration::from_millis(u64::wrapping_mul(decisecs, 100));

  Ok(duration)
}

const fn duration_to_max_resp_code(
  duration: Duration,
) -> core::result::Result<u8, console_core_never::Never> {
  let Ok(total_millis) = duration.total_millis();
  let decisecs = total_millis / 100;

  Ok(match decisecs {
    0..=127 => {
      console_core_number_conversion::const_wrapped_integer!(unsigned u64 => u8, decisecs)
    }
    128..=31743 => {
      let Ok(exponent) = WithinLimits(56u32).subtract(decisecs.leading_zeros());
      let Ok(shift) = WithinLimits(exponent).add(3);
      let mantissa = decisecs.wrapping_shr(shift);
      let exp =
        console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u8, exponent);
      0x80
        | exp.wrapping_shl(4)
        | (console_core_number_conversion::const_wrapped_integer!(unsigned u64 => u8, mantissa)
          & 0x0f)
    }
    31744.. => 0xff,
  })
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetGroupManagementProtocolPacket<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetGroupManagementProtocolRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => write!(f, "IGMP ({err})"),
    }
  }
}

impl fmt::Display for InternetGroupManagementProtocolRepresentation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetGroupManagementProtocolRepresentation::MembershipQuery {
        max_resp_time,
        group_addr,
        version,
      } => write!(
        f,
        "IGMP membership query max_resp_time={max_resp_time} group_addr={group_addr} version={version:?}"
      ),
      InternetGroupManagementProtocolRepresentation::MembershipReport {
        group_addr,
        version,
      } => write!(
        f,
        "IGMP membership report group_addr={group_addr} version={version:?}"
      ),
      InternetGroupManagementProtocolRepresentation::LeaveGroup { group_addr } => {
        write!(f, "IGMP leave group group_addr={group_addr})")
      }
    }
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for InternetGroupManagementProtocolPacket<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match InternetGroupManagementProtocolPacket::new_checked(buffer) {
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
    let Ok(packet) = InternetGroupManagementProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&LEAVE_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(msg_type, Message::LeaveGroup);
    let Ok(max_resp_code) = packet.max_resp_code();
    assert_eq!(max_resp_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x269);
    let Ok(group_addr) = packet.group_addr();
    assert_eq!(
      group_addr,
      InternetProtocolVersion4Address::from_octets([224, 0, 6, 150])
    );
    let Ok(verify_checksum) = packet.verify_checksum();
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  #[test]
  fn test_report_deconstruct() {
    let Ok(packet) = InternetGroupManagementProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(msg_type, Message::MembershipReportV2);
    let Ok(max_resp_code) = packet.max_resp_code();
    assert_eq!(max_resp_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x08da);
    let Ok(group_addr) = packet.group_addr();
    assert_eq!(
      group_addr,
      InternetProtocolVersion4Address::from_octets([225, 0, 0, 37])
    );
    let Ok(verify_checksum) = packet.verify_checksum();
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  #[test]
  fn test_leave_construct() {
    let mut bytes = vec![0xa5; 8];
    let Ok(mut packet) = InternetGroupManagementProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(Message::LeaveGroup);
    let Ok(()) = packet.set_max_resp_code(0);
    let Ok(()) = packet.set_group_address(InternetProtocolVersion4Address::from_octets([
      224, 0, 6, 150,
    ]));
    let Ok(()) = packet.fill_checksum();
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&LEAVE_PACKET_BYTES)
    );
  }

  #[test]
  fn test_report_construct() {
    let mut bytes = vec![0xa5; 8];
    let Ok(mut packet) = InternetGroupManagementProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(Message::MembershipReportV2);
    let Ok(()) = packet.set_max_resp_code(0);
    let Ok(()) = packet.set_group_address(InternetProtocolVersion4Address::from_octets([
      225, 0, 0, 37,
    ]));
    let Ok(()) = packet.fill_checksum();
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPORT_PACKET_BYTES)
    );
  }

  #[test]
  fn max_resp_time_to_duration_and_back() {
    for i in 0..256usize {
      let Ok(time1) = console_core_number_conversion::wrapped::<_, u8>(i);
      let Ok(duration) = max_resp_code_to_duration(time1);
      let Ok(time2) = duration_to_max_resp_code(duration);
      assert!(time1 == time2);
    }
  }

  #[test]
  fn duration_to_max_resp_time_max() {
    for duration in 31744..65536 {
      let Ok(time) = duration_to_max_resp_code({
        let Ok(explicit_value) = Duration::from_millis(u64::wrapping_mul(duration, 100));
        explicit_value
      });
      assert_eq!(time, 0xFF);
    }
  }
}
