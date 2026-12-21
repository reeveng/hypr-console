use crate::network_byte_order::NetworkEndian;
use core::{cmp, fmt};

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::internet_protocol::checksum;
use crate::wire::{InternetProtocolVersion4Packet, InternetProtocolVersion4Representation};

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion4Message(u8) {
        EchoReply      =  0,
        DstUnreachable =  3,
        Redirect       =  5,
        EchoRequest    =  8,
        RouterAdvert   =  9,
        RouterSolicit  = 10,
        TimeExceeded   = 11,
        ParamProblem   = 12,
        Timestamp      = 13,
        TimestampReply = 14
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion4Message {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion4Message::EchoReply => write!(f, "echo reply"),
      InternetControlMessageProtocolVersion4Message::DstUnreachable => {
        write!(f, "destination unreachable")
      }
      InternetControlMessageProtocolVersion4Message::Redirect => write!(f, "message redirect"),
      InternetControlMessageProtocolVersion4Message::EchoRequest => write!(f, "echo request"),
      InternetControlMessageProtocolVersion4Message::RouterAdvert => {
        write!(f, "router advertisement")
      }
      InternetControlMessageProtocolVersion4Message::RouterSolicit => {
        write!(f, "router solicitation")
      }
      InternetControlMessageProtocolVersion4Message::TimeExceeded => write!(f, "time exceeded"),
      InternetControlMessageProtocolVersion4Message::ParamProblem => {
        write!(f, "parameter problem")
      }
      InternetControlMessageProtocolVersion4Message::Timestamp => write!(f, "timestamp"),
      InternetControlMessageProtocolVersion4Message::TimestampReply => {
        write!(f, "timestamp reply")
      }
      InternetControlMessageProtocolVersion4Message::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion4DstUnreachable(u8) {
        NetUnreachable   =  0,
        HostUnreachable  =  1,
        ProtoUnreachable =  2,
        PortUnreachable  =  3,
        FragRequired     =  4,
        SrcRouteFailed   =  5,
        DstNetUnknown    =  6,
        DstHostUnknown   =  7,
        SrcHostIsolated  =  8,
        NetProhibited    =  9,
        HostProhibited   = 10,
        NetUnreachToS    = 11,
        HostUnreachToS   = 12,
        CommProhibited   = 13,
        HostPrecedViol   = 14,
        PrecedCutoff     = 15
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion4DstUnreachable {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion4DstUnreachable::NetUnreachable => {
        write!(f, "destination network unreachable")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::HostUnreachable => {
        write!(f, "destination host unreachable")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::ProtoUnreachable => {
        write!(f, "destination protocol unreachable")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::PortUnreachable => {
        write!(f, "destination port unreachable")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::FragRequired => {
        write!(f, "fragmentation required, and DF flag set")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::SrcRouteFailed => {
        write!(f, "source route failed")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::DstNetUnknown => {
        write!(f, "destination network unknown")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::DstHostUnknown => {
        write!(f, "destination host unknown")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::SrcHostIsolated => {
        write!(f, "source host isolated")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::NetProhibited => {
        write!(f, "network administratively prohibited")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::HostProhibited => {
        write!(f, "host administratively prohibited")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::NetUnreachToS => {
        write!(f, "network unreachable for ToS")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::HostUnreachToS => {
        write!(f, "host unreachable for ToS")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::CommProhibited => {
        write!(f, "communication administratively prohibited")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::HostPrecedViol => {
        write!(f, "host precedence violation")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::PrecedCutoff => {
        write!(f, "precedence cutoff in effect")
      }
      InternetControlMessageProtocolVersion4DstUnreachable::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion4Redirect(u8) {
        Net     = 0,
        Host    = 1,
        NetToS  = 2,
        HostToS = 3
    }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion4TimeExceeded(u8) {
        TtlExpired  = 0,
        FragExpired = 1
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion4TimeExceeded {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion4TimeExceeded::TtlExpired => {
        write!(f, "time-to-live exceeded in transit")
      }
      InternetControlMessageProtocolVersion4TimeExceeded::FragExpired => {
        write!(f, "fragment reassembly time exceeded")
      }
      InternetControlMessageProtocolVersion4TimeExceeded::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion4ParamProblem(u8) {
        AtPointer     = 0,
        MissingOption = 1,
        BadLength     = 2
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InternetControlMessageProtocolVersion4Packet<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: u32 = 0;
  pub const CODE: u32 = 1;
  pub const CHECKSUM: Field = 2..4;

  pub const UNUSED: Field = 4..8;

  pub const ECHO_IDENT: Field = 4..6;
  pub const ECHO_SEQNO: Field = 6..8;

  pub const HEADER_END: u32 = 8;
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion4Packet<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<
    InternetControlMessageProtocolVersion4Packet<T>,
    console_core_never::Never,
  > {
    Ok(InternetControlMessageProtocolVersion4Packet { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetControlMessageProtocolVersion4Packet<T>> {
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

    match crate::explicit_answers::Flag::from(len < field::HEADER_END) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn msg_type(
    &self,
  ) -> core::result::Result<
    InternetControlMessageProtocolVersion4Message,
    console_core_never::Never,
  > {
    let data = self.buffer.as_ref();

    Ok(InternetControlMessageProtocolVersion4Message::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::TYPE);
      byte
    }))
  }

  #[inline]
  pub fn msg_code(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::CODE)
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
  pub fn echo_ident(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::ECHO_IDENT);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn echo_seq_no(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u16({
        let Ok(part) = crate::slice_storage::region(data, field::ECHO_SEQNO);
        part
      });
      explicit_value
    })
  }

  pub fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(msg_type) = self.msg_type();

    Ok(match msg_type {
      InternetControlMessageProtocolVersion4Message::EchoRequest => field::ECHO_SEQNO.end,
      InternetControlMessageProtocolVersion4Message::EchoReply => field::ECHO_SEQNO.end,
      InternetControlMessageProtocolVersion4Message::DstUnreachable => field::UNUSED.end,
      InternetControlMessageProtocolVersion4Message::Redirect
      | InternetControlMessageProtocolVersion4Message::RouterAdvert
      | InternetControlMessageProtocolVersion4Message::RouterSolicit
      | InternetControlMessageProtocolVersion4Message::TimeExceeded
      | InternetControlMessageProtocolVersion4Message::ParamProblem
      | InternetControlMessageProtocolVersion4Message::Timestamp
      | InternetControlMessageProtocolVersion4Message::TimestampReply
      | InternetControlMessageProtocolVersion4Message::Unknown(_) => field::UNUSED.end,
    })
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

impl<'a, T: AsRef<[u8]> + ?Sized> InternetControlMessageProtocolVersion4Packet<&'a T> {
  #[inline]
  pub fn data(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(header_len) = self.header_len();

    crate::slice_storage::region(data, header_len..)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion4Packet<T> {
  #[inline]
  pub fn set_msg_type(
    &mut self,
    value: InternetControlMessageProtocolVersion4Message,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
      crate::wire::internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4Message,
    >>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::TYPE, octet);
      }
    };

    Ok(())
  }

  #[inline]
  pub fn set_msg_code(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::CODE, octet);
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
  pub fn set_echo_ident(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::ECHO_IDENT);
          part
        },
        value,
      );

      write_u16
    };

    Ok(())
  }

  #[inline]
  pub fn set_echo_seq_no(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u16) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::ECHO_SEQNO);
          part
        },
        value,
      );

      write_u16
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

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> InternetControlMessageProtocolVersion4Packet<&mut T> {
  #[inline]
  pub fn data_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let range = header_len..;
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, range)
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for InternetControlMessageProtocolVersion4Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum InternetControlMessageProtocolVersion4Representation<'a> {
  EchoRequest {
    ident: u16,
    seq_no: u16,
    data: &'a [u8],
  },
  EchoReply {
    ident: u16,
    seq_no: u16,
    data: &'a [u8],
  },
  DstUnreachable {
    reason: InternetControlMessageProtocolVersion4DstUnreachable,
    header: InternetProtocolVersion4Representation,
    data: &'a [u8],
  },
  TimeExceeded {
    reason: InternetControlMessageProtocolVersion4TimeExceeded,
    header: InternetProtocolVersion4Representation,
    data: &'a [u8],
  },
}

impl<'a> InternetControlMessageProtocolVersion4Representation<'a> {
  pub fn parse<T>(
    packet: &InternetControlMessageProtocolVersion4Packet<&'a T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<InternetControlMessageProtocolVersion4Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    {
      let match_value = {
        let Ok(rx) = checksum_caps
          .internet_control_message_protocol_version_4
          .rx();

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

    let Ok(msg_type) = packet.msg_type();
    let Ok(msg_code) = packet.msg_code();

    match (msg_type, msg_code) {
      (InternetControlMessageProtocolVersion4Message::EchoRequest, 0) => {
        let Ok(ident) = packet.echo_ident();
        let Ok(seq_no) = packet.echo_seq_no();
        let Ok(data) = packet.data();

        Ok(
          InternetControlMessageProtocolVersion4Representation::EchoRequest {
            ident,
            seq_no,
            data,
          },
        )
      }

      (InternetControlMessageProtocolVersion4Message::EchoReply, 0) => {
        let Ok(ident) = packet.echo_ident();
        let Ok(seq_no) = packet.echo_seq_no();
        let Ok(data) = packet.data();

        Ok(
          InternetControlMessageProtocolVersion4Representation::EchoReply {
            ident,
            seq_no,
            data,
          },
        )
      }

      (InternetControlMessageProtocolVersion4Message::DstUnreachable, code) => {
        let Ok(data) = packet.data();
        let ip_packet = InternetProtocolVersion4Packet::new_checked(data)?;

        let Ok(packet_data) = packet.data();
        let Ok(header_len) = ip_packet.header_len();
        let payload = {
          let Ok(part) = crate::slice_storage::region(packet_data, u32::from(header_len)..);
          part
        };

        match ({
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
          length
        })
        .cmp(&8)
        {
          core::cmp::Ordering::Less => {
            return Err(Error);
          }
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
        }

        Ok(
          InternetControlMessageProtocolVersion4Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion4DstUnreachable::from(code),
            header: InternetProtocolVersion4Representation {
              src_addr: {
                let Ok(explicit_value) = ip_packet.src_addr();
                explicit_value
              },
              dst_addr: {
                let Ok(explicit_value) = ip_packet.dst_addr();
                explicit_value
              },
              next_header: {
                let Ok(explicit_value) = ip_packet.next_header();
                explicit_value
              },
              payload_len: {
                let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
                length
              },
              hop_limit: {
                let Ok(explicit_value) = ip_packet.hop_limit();
                explicit_value
              },
            },
            data: payload,
          },
        )
      }

      (InternetControlMessageProtocolVersion4Message::TimeExceeded, code) => {
        let Ok(data) = packet.data();
        let ip_packet = InternetProtocolVersion4Packet::new_checked(data)?;

        let Ok(packet_data) = packet.data();
        let Ok(header_len) = ip_packet.header_len();
        let payload = {
          let Ok(part) = crate::slice_storage::region(packet_data, u32::from(header_len)..);
          part
        };

        match ({
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
          length
        })
        .cmp(&8)
        {
          core::cmp::Ordering::Less => {
            return Err(Error);
          }
          core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
        }

        Ok(
          InternetControlMessageProtocolVersion4Representation::TimeExceeded {
            reason: InternetControlMessageProtocolVersion4TimeExceeded::from(code),
            header: InternetProtocolVersion4Representation {
              src_addr: {
                let Ok(explicit_value) = ip_packet.src_addr();
                explicit_value
              },
              dst_addr: {
                let Ok(explicit_value) = ip_packet.dst_addr();
                explicit_value
              },
              next_header: {
                let Ok(explicit_value) = ip_packet.next_header();
                explicit_value
              },
              payload_len: {
                let Ok(length) = console_core_number_conversion::fitted::<_, u32>(payload.len());
                length
              },
              hop_limit: {
                let Ok(explicit_value) = ip_packet.hop_limit();
                explicit_value
              },
            },
            data: payload,
          },
        )
      }

      _ => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      &InternetControlMessageProtocolVersion4Representation::EchoRequest { data, .. }
      | &InternetControlMessageProtocolVersion4Representation::EchoReply { data, .. } => {
        u32::wrapping_add(field::ECHO_SEQNO.end, {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        })
      }
      &InternetControlMessageProtocolVersion4Representation::DstUnreachable {
        header,
        data,
        ..
      }
      | &InternetControlMessageProtocolVersion4Representation::TimeExceeded {
        header,
        data,
        ..
      } => {
        let Ok(buffer_len) = header.buffer_len();

        u32::wrapping_add(u32::wrapping_add(field::UNUSED.end, buffer_len), {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        })
      }
    })
  }

  pub fn emit<T>(
    &self,
    packet: &mut InternetControlMessageProtocolVersion4Packet<&mut T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    {
      let Ok(()) = packet.set_msg_code(0);

      match *self {
        InternetControlMessageProtocolVersion4Representation::EchoRequest {
          ident,
          seq_no,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion4Message::EchoRequest);
          let Ok(()) = packet.set_msg_code(0);
          let Ok(()) = packet.set_echo_ident(ident);
          let Ok(()) = packet.set_echo_seq_no(seq_no);
          let Ok(data_mut) = packet.data_mut();
          let data_len = cmp::min(
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data_mut.len());
              length
            },
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
              length
            },
          );
          let Ok(packet_data_mut) = packet.data_mut();

          {
            let Ok(()) = crate::slice_storage::copy(
              {
                let Ok(part) = crate::slice_storage::region_mut(packet_data_mut, ..data_len);
                part
              },
              {
                let Ok(part) = crate::slice_storage::region(data, ..data_len);
                part
              },
            );
          }
        }

        InternetControlMessageProtocolVersion4Representation::EchoReply {
          ident,
          seq_no,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion4Message::EchoReply);
          let Ok(()) = packet.set_msg_code(0);
          let Ok(()) = packet.set_echo_ident(ident);
          let Ok(()) = packet.set_echo_seq_no(seq_no);
          let Ok(data_mut) = packet.data_mut();
          let data_len = cmp::min(
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data_mut.len());
              length
            },
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
              length
            },
          );
          let Ok(packet_data_mut) = packet.data_mut();

          {
            let Ok(()) = crate::slice_storage::copy(
              {
                let Ok(part) = crate::slice_storage::region_mut(packet_data_mut, ..data_len);
                part
              },
              {
                let Ok(part) = crate::slice_storage::region(data, ..data_len);
                part
              },
            );
          }
        }

        InternetControlMessageProtocolVersion4Representation::DstUnreachable {
          reason,
          header,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion4Message::DstUnreachable);
          let Ok(()) = packet.set_msg_code(<u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4DstUnreachable,
        >>::from(reason));

          let Ok(data_mut) = packet.data_mut();
          let Ok(mut ip_packet) = InternetProtocolVersion4Packet::new_unchecked(data_mut);
          let Ok(()) = header.emit(&mut ip_packet, checksum_caps);
          let Ok(inner) = ip_packet.into_inner();
          let Ok(buffer_len) = header.buffer_len();
          let payload = {
            let Ok(part) = crate::slice_storage::region_mut(inner, buffer_len..);
            part
          };

          {
            let Ok(()) = crate::slice_storage::copy(payload, data);
          }
        }

        InternetControlMessageProtocolVersion4Representation::TimeExceeded {
          reason,
          header,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion4Message::TimeExceeded);
          let Ok(()) = packet.set_msg_code(<u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4TimeExceeded,
        >>::from(reason));

          let Ok(data_mut) = packet.data_mut();
          let Ok(mut ip_packet) = InternetProtocolVersion4Packet::new_unchecked(data_mut);
          let Ok(()) = header.emit(&mut ip_packet, checksum_caps);
          let Ok(inner) = ip_packet.into_inner();
          let Ok(buffer_len) = header.buffer_len();
          let payload = {
            let Ok(part) = crate::slice_storage::region_mut(inner, buffer_len..);
            part
          };

          {
            let Ok(()) = crate::slice_storage::copy(payload, data);
          }
        }
      }

      {
        let Ok(tx) = checksum_caps
          .internet_control_message_protocol_version_4
          .tx();

        match tx {
          crate::explicit_answers::ChecksumComputation::Computed => {
            let Ok(fill_checksum) = packet.fill_checksum();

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

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetControlMessageProtocolVersion4Packet<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetControlMessageProtocolVersion4Representation::parse(
      self,
      &ChecksumCapabilities::default(),
    ) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "ICMPv4 ({err})")?;
        let Ok(msg_type) = self.msg_type();
        write!(f, " type={:?}", msg_type)?;

        let Ok(own_msg_type) = self.msg_type();

        match own_msg_type {
          InternetControlMessageProtocolVersion4Message::DstUnreachable => {
            let Ok(msg_code) = self.msg_code();

            write!(
              f,
              " code={:?}",
              InternetControlMessageProtocolVersion4DstUnreachable::from(msg_code)
            )
          }
          InternetControlMessageProtocolVersion4Message::TimeExceeded => {
            let Ok(msg_code) = self.msg_code();

            write!(
              f,
              " code={:?}",
              InternetControlMessageProtocolVersion4TimeExceeded::from(msg_code)
            )
          }
          InternetControlMessageProtocolVersion4Message::EchoReply
          | InternetControlMessageProtocolVersion4Message::Redirect
          | InternetControlMessageProtocolVersion4Message::EchoRequest
          | InternetControlMessageProtocolVersion4Message::RouterAdvert
          | InternetControlMessageProtocolVersion4Message::RouterSolicit
          | InternetControlMessageProtocolVersion4Message::ParamProblem
          | InternetControlMessageProtocolVersion4Message::Timestamp
          | InternetControlMessageProtocolVersion4Message::TimestampReply
          | InternetControlMessageProtocolVersion4Message::Unknown(_) => {
            let Ok(msg_code) = self.msg_code();

            write!(f, " code={}", msg_code)
          }
        }
      }
    }
  }
}

impl<'a> fmt::Display for InternetControlMessageProtocolVersion4Representation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion4Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => write!(
        f,
        "ICMPv4 echo request id={} seq={} len={}",
        ident,
        seq_no,
        {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
          length
        }
      ),
      InternetControlMessageProtocolVersion4Representation::EchoReply {
        ident,
        seq_no,
        data,
      } => write!(f, "ICMPv4 echo reply id={} seq={} len={}", ident, seq_no, {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      }),
      InternetControlMessageProtocolVersion4Representation::DstUnreachable { reason, .. } => {
        write!(f, "ICMPv4 destination unreachable ({reason})")
      }
      InternetControlMessageProtocolVersion4Representation::TimeExceeded { reason, .. } => {
        write!(f, "ICMPv4 time exceeded ({reason})")
      }
    }
  }
}

use crate::wire::pretty_print::{PrettyIndent, PrettyPrint};

impl<T: AsRef<[u8]>> PrettyPrint for InternetControlMessageProtocolVersion4Packet<T> {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    f: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result {
    let packet = match InternetControlMessageProtocolVersion4Packet::new_checked(buffer) {
      Err(err) => return write!(f, "{indent}({err})"),
      Ok(packet) => packet,
    };
    write!(f, "{indent}{packet}")?;

    let Ok(msg_type) = packet.msg_type();

    match msg_type {
      InternetControlMessageProtocolVersion4Message::DstUnreachable
      | InternetControlMessageProtocolVersion4Message::TimeExceeded => {
        indent.increase(f)?;
        let Ok(data) = packet.data();

        match super::InternetProtocolVersion4Packet::new_checked(data) {
          Ok(quoted) => write!(f, "{indent}{quoted}"),
          Err(error) => write!(f, "{indent}({error})"),
        }
      }
      InternetControlMessageProtocolVersion4Message::EchoReply
      | InternetControlMessageProtocolVersion4Message::Redirect
      | InternetControlMessageProtocolVersion4Message::EchoRequest
      | InternetControlMessageProtocolVersion4Message::RouterAdvert
      | InternetControlMessageProtocolVersion4Message::RouterSolicit
      | InternetControlMessageProtocolVersion4Message::ParamProblem
      | InternetControlMessageProtocolVersion4Message::Timestamp
      | InternetControlMessageProtocolVersion4Message::TimestampReply
      | InternetControlMessageProtocolVersion4Message::Unknown(_) => Ok(()),
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static ECHO_PACKET_BYTES: [u8; 12] = [
    0x08, 0x00, 0x8e, 0xfe, 0x12, 0x34, 0xab, 0xcd, 0xaa, 0x00, 0x00, 0xff,
  ];

  static ECHO_DATA_BYTES: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  #[test]
  fn test_echo_deconstruct() {
    let Ok(packet) = InternetControlMessageProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion4Message::EchoRequest
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x8efe);
    let Ok(echo_ident) = packet.echo_ident();
    assert_eq!(echo_ident, 0x1234);
    let Ok(echo_seq_no) = packet.echo_seq_no();
    assert_eq!(echo_seq_no, 0xabcd);
    let Ok(data) = packet.data();
    assert_eq!(
      data,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_DATA_BYTES)
    );
    let Ok(verify_checksum) = packet.verify_checksum();
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
  }

  #[test]
  fn test_echo_construct() {
    let mut bytes = vec![0xa5; 12];
    let Ok(mut packet) = InternetControlMessageProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(InternetControlMessageProtocolVersion4Message::EchoRequest);
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.set_echo_ident(0x1234);
    let Ok(()) = packet.set_echo_seq_no(0xabcd);
    let Ok(data_mut) = packet.data_mut();
    let Ok(()) = crate::slice_storage::copy(
      data_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_DATA_BYTES),
    );
    let Ok(()) = packet.fill_checksum();
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&*inner),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  fn echo_packet_repr() -> core::result::Result<
    InternetControlMessageProtocolVersion4Representation<'static>,
    console_core_never::Never,
  > {
    Ok(
      InternetControlMessageProtocolVersion4Representation::EchoRequest {
        ident: 0x1234,
        seq_no: 0xabcd,
        data: &ECHO_DATA_BYTES,
      },
    )
  }

  #[test]
  fn test_echo_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetControlMessageProtocolVersion4Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES),
    );
    let repr = InternetControlMessageProtocolVersion4Representation::parse(
      &packet,
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(repr, {
      let Ok(explicit_value) = echo_packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_echo_emit() {
    let Ok(repr) = echo_packet_repr();

    let mut bytes = vec![
      0xa5;
      {
        let Ok(native) = console_core_number_conversion::index({
          let Ok(explicit_value) = repr.buffer_len();
          explicit_value
        });
        native
      }
      .min(65535)
    ];

    let Ok(mut packet) = InternetControlMessageProtocolVersion4Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut packet, &ChecksumCapabilities::default());
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      ::core::convert::AsRef::<[_]>::as_ref(&*inner),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_check_len() {
    let bytes = [0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(
      InternetControlMessageProtocolVersion4Packet::new_checked(&[]),
      Err(Error)
    );
    assert_eq!(
      InternetControlMessageProtocolVersion4Packet::new_checked({
        let [_explicit_part @ .., _, _, _, _] = &bytes;
        let _explicit_slice: &[_] = _explicit_part;
        _explicit_slice
      }),
      Err(Error)
    );
    assert!(matches!(
      InternetControlMessageProtocolVersion4Packet::new_checked(bytes.as_slice()),
      Ok(_packet)
    ));
  }
}
