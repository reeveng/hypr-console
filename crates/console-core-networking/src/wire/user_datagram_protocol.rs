use crate::network_byte_order::NetworkEndian;
use core::fmt;

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetAddress, InternetProtocol};

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UserDatagramProtocolPacket<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const SRC_PORT: Field = 0..2;
  pub const DST_PORT: Field = 2..4;
  pub const LENGTH: Field = 4..6;
  pub const CHECKSUM: Field = 6..8;

  pub fn payload(length: u16) -> core::result::Result<Field, console_core_never::Never> {
    Ok(CHECKSUM.end..(u32::from(length)))
  }
}

pub const UDP_HEADER_LEN: u32 = field::CHECKSUM.end;

impl<T: AsRef<[u8]>> UserDatagramProtocolPacket<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<UserDatagramProtocolPacket<T>, console_core_never::Never> {
    Ok(UserDatagramProtocolPacket { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<UserDatagramProtocolPacket<T>> {
    let Ok(packet) = Self::new_unchecked(buffer);
    packet.check_len()?;
    Ok(packet)
  }

  pub fn check_len(&self) -> Result<()> {
    let buffer_len = {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
      length
    };

    match buffer_len.cmp(&UDP_HEADER_LEN) {
      core::cmp::Ordering::Less => Err(Error),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        let Ok(length) = self.len();
        let field_len = u32::from(length);

        match crate::explicit_answers::Flag::from(
          !(UDP_HEADER_LEN..=buffer_len).contains(&field_len),
        ) {
          crate::explicit_answers::Flag::Set => Err(Error),
          crate::explicit_answers::Flag::Clear => Ok(()),
        }
      }
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn src_port(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::SRC_PORT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn dst_port(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::DST_PORT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  #[allow(
    clippy::len_without_is_empty,
    reason = "len reads the UDP length field including the header, even on a packet with no payload"
  )]
  pub fn len(&self) -> core::result::Result<u16, console_core_never::Never> {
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

  pub fn verify_partial_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    let Ok(length) = self.len();
    let pseudo_header = match checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::UserDatagramProtocol,
      u32::from(length),
    ) {
      Ok(value) => value,
      Err(crate::wire::Error) => {
        net_debug!("Mismatched IP address families");
        return Ok(crate::explicit_answers::ChecksumValidity::Invalid);
      }
    };
    let Ok(checksum) = self.checksum();

    Ok(crate::explicit_answers::ChecksumValidity::from(
      pseudo_header == checksum,
    ))
  }

  pub fn verify_checksum(
    &self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    {
      let Ok(checksum) = self.checksum();

      match checksum {
        0 => {
          return Ok(crate::explicit_answers::ChecksumValidity::from(matches!(
            (src_addr, dst_addr),
            (
              InternetAddress::InternetProtocolVersion4(_),
              InternetAddress::InternetProtocolVersion4(_)
            )
          )));
        }
        1.. => {}
      }
    }

    let data = self.buffer.as_ref();
    let Ok(length) = self.len();
    let pseudo_header = match checksum::pseudo_header(
      src_addr,
      dst_addr,
      InternetProtocol::UserDatagramProtocol,
      u32::from(length),
    ) {
      Ok(value) => value,
      Err(crate::wire::Error) => {
        net_debug!("Mismatched IP address families");
        return Ok(crate::explicit_answers::ChecksumValidity::Invalid);
      }
    };
    let Ok(own_length) = self.len();
    let Ok(combine) = checksum::combine(&[pseudo_header, {
      let Ok(explicit_value) = checksum::data({
        let Ok(part) = crate::slice_storage::region(data, ..u32::from(own_length));
        part
      });
      explicit_value
    }]);

    Ok(crate::explicit_answers::ChecksumValidity::from(
      combine == !0,
    ))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> UserDatagramProtocolPacket<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(length) = self.len();
    let data = self.buffer.as_ref();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::payload(length);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> UserDatagramProtocolPacket<T> {
  #[inline]
  pub fn set_src_port(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::SRC_PORT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_dst_port(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::DST_PORT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_len(&mut self, value: u16) -> core::result::Result<(), console_core_never::Never> {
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

  pub fn fill_checksum(
    &mut self,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_checksum(0);
      let checksum = {
        let data = self.buffer.as_ref();
        let Ok(length) = self.len();
        let pseudo_header = match checksum::pseudo_header(
          src_addr,
          dst_addr,
          InternetProtocol::UserDatagramProtocol,
          u32::from(length),
        ) {
          Ok(value) => value,
          Err(crate::wire::Error) => {
            net_debug!("Mismatched IP address families");
            return Ok(());
          }
        };
        let Ok(own_length) = self.len();
        let Ok(combine) = checksum::combine(&[pseudo_header, {
          let Ok(explicit_value) = checksum::data({
            let Ok(part) = crate::slice_storage::region(data, ..u32::from(own_length));
            part
          });
          explicit_value
        }]);

        !combine
      };

      let Ok(set_checksum) = self.set_checksum(match checksum {
        0 => 0xffff,
        _ => checksum,
      });

      set_checksum
    };

    Ok(())
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(length) = self.len();
    let data = self.buffer.as_mut();

    Ok({
      let Ok(part) = crate::slice_storage::region_mut(data, {
        let Ok(explicit_value) = field::payload(length);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for UserDatagramProtocolPacket<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct UserDatagramProtocolRepresentation {
  pub src_port: u16,
  pub dst_port: u16,
}

impl UserDatagramProtocolRepresentation {
  pub fn parse<T>(
    packet: &UserDatagramProtocolPacket<&T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<UserDatagramProtocolRepresentation>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    Self::parse_check_len(packet)?;

    {
      let match_value = {
        let Ok(rx) = checksum_caps.user_datagram_protocol.rx();

        match crate::explicit_answers::Flag::from(matches!(
          rx,
          crate::explicit_answers::ChecksumComputation::Computed
        )) {
          crate::explicit_answers::Flag::Set => crate::explicit_answers::Flag::from(!matches!(
            {
              let Ok(explicit_value) = packet.verify_checksum(src_addr, dst_addr);
              explicit_value
            },
            crate::explicit_answers::ChecksumValidity::Valid
          )),
          crate::explicit_answers::Flag::Clear => crate::explicit_answers::Flag::Clear,
        }
      };

      match match_value {
        crate::explicit_answers::Flag::Set => return Err(Error),
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    let Ok(src_port) = packet.src_port();
    let Ok(dst_port) = packet.dst_port();

    Ok(UserDatagramProtocolRepresentation { src_port, dst_port })
  }

  fn parse_check_len<T>(packet: &UserDatagramProtocolPacket<&T>) -> Result<()>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    {
      Self::parse_dst_port(packet)?;
    }

    Ok(())
  }

  fn parse_dst_port<T>(packet: &UserDatagramProtocolPacket<&T>) -> Result<()>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    let Ok(dst_port) = packet.dst_port();

    match dst_port {
      0 => {
        return Err(Error);
      }
      1.. => {}
    }

    Ok(())
  }

  pub const fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(UDP_HEADER_LEN)
  }

  pub fn emit<T>(
    &self,
    packet: &mut UserDatagramProtocolPacket<&mut T>,
    src_addr: &InternetAddress,
    dst_addr: &InternetAddress,
    payload_len: u32,
    emit_payload: impl FnOnce(&mut [u8]),
    checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    {
      let Ok(()) = packet.set_src_port(self.src_port);
      let Ok(()) = packet.set_dst_port(self.dst_port);
      let Ok(()) = packet.set_len(
        match console_core_number_conversion::wrapped::<_, u16>(
          (::core::num::Wrapping(UDP_HEADER_LEN) + ::core::num::Wrapping(payload_len)).0,
        ) {
          Ok(converted_position) => converted_position,
        },
      );
      let Ok(payload_mut) = packet.payload_mut();
      emit_payload(payload_mut);

      {
        let Ok(tx) = checksum_caps.user_datagram_protocol.tx();

        match tx {
          crate::explicit_answers::ChecksumComputation::Computed => {
            let Ok(fill_checksum) = packet.fill_checksum(src_addr, dst_addr);

            fill_checksum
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

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for UserDatagramProtocolPacket<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let Ok(src_port) = self.src_port();
    let Ok(dst_port) = self.dst_port();
    let Ok(payload) = self.payload();

    write!(f, "UDP src={} dst={} len={}", src_port, dst_port, {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
      length
    })
  }
}

impl fmt::Display for UserDatagramProtocolRepresentation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "UDP src={} dst={}", self.src_port, self.dst_port)
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for UserDatagramProtocolPacket<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    match UserDatagramProtocolPacket::new_checked(buffer) {
      Err(err) => write!(f, "{indent}({err})"),
      Ok(packet) => write!(f, "{indent}{packet}"),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::InternetProtocolVersion4Address;
  use console_core_arithmetic::WithinLimitsAdd;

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
    let Ok(packet) = UserDatagramProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES),
    );
    let Ok(src_port) = packet.src_port();
    assert_eq!(src_port, 48896);
    let Ok(dst_port) = packet.dst_port();
    assert_eq!(dst_port, 53);
    let Ok(length) = packet.len();
    assert_eq!(length, 12);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x124d);
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES)
    );
    let Ok(verify_checksum) = packet.verify_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  #[test]
  fn test_construct() {
    let mut bytes = vec![0xa5; 12];
    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_src_port(48896);
    let Ok(()) = packet.set_dst_port(53);
    let Ok(()) = packet.set_len(12);
    let Ok(()) = packet.set_checksum(0xffff);
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&PAYLOAD_BYTES),
    );
    let Ok(()) = packet.fill_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_impossible_len() {
    let mut bytes = vec![0; 12];
    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_len(4);
    assert_eq!(packet.check_len(), Err(Error));
  }

  #[test]
  fn test_zero_checksum() {
    let mut bytes = vec![0; 8];
    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_src_port(1);
    let Ok(()) = packet.set_dst_port(31881);
    let Ok(()) = packet.set_len(8);
    let Ok(()) = packet.fill_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0xffff);
  }

  #[test]
  fn test_no_checksum() {
    let mut bytes = vec![0; 8];
    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_src_port(1);
    let Ok(()) = packet.set_dst_port(31881);
    let Ok(()) = packet.set_len(8);
    let Ok(()) = packet.set_checksum(0);
    let Ok(verify_checksum) = packet.verify_checksum(
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
    );
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  fn packet_repr()
  -> core::result::Result<UserDatagramProtocolRepresentation, console_core_never::Never> {
    Ok(UserDatagramProtocolRepresentation {
      src_port: 48896,
      dst_port: 53,
    })
  }

  #[test]
  fn test_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = UserDatagramProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES),
    );
    let repr = UserDatagramProtocolRepresentation::parse(
      &packet,
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_emit() {
    let Ok(repr) = packet_repr();

    let mut bytes = vec![
      0xa5;
      {
        let Ok(native) = console_core_number_conversion::index(
          {
            let Ok(explicit_value) = repr.header_len();
            explicit_value
          }
          .within_limits_add({
            let Ok(size) = console_core_number_conversion::fitted::<_, u32>(PAYLOAD_BYTES.len());
            size
          }),
        );
        native
      }
      .min(65535)
    ];

    let Ok(mut packet) = UserDatagramProtocolPacket::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(
      &mut packet,
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(PAYLOAD_BYTES.len());
        length
      },
      |payload| {
        let Ok(()) = crate::slice_storage::copy(payload, &PAYLOAD_BYTES);
      },
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PACKET_BYTES)
    );
  }

  #[test]
  fn test_checksum_omitted() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = UserDatagramProtocolPacket::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&NO_CHECKSUM_PACKET),
    );
    let repr = UserDatagramProtocolRepresentation::parse(
      &packet,
      &Into::<crate::wire::InternetAddress>::into(SRC_ADDR),
      &Into::<crate::wire::InternetAddress>::into(DST_ADDR),
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(repr, {
      let Ok(explicit_value) = packet_repr();
      explicit_value
    });
    Ok(())
  }
}
