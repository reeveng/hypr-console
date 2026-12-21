use crate::network_byte_order::NetworkEndian;
use core::{cmp, fmt};

use super::{Error, Result};
use crate::device::ChecksumCapabilities;
use crate::wire::MulticastListenerDiscoveryRepresentation;
use crate::wire::NeighborDiscoveryRepresentation;
use crate::wire::internet_protocol::checksum;
use crate::wire::{IPV6_HEADER_LEN, IPV6_MIN_MTU};
use crate::wire::{
  InternetProtocol, InternetProtocolVersion6Address, InternetProtocolVersion6Packet,
  InternetProtocolVersion6Representation,
};

const MAX_ERROR_PACKET_LEN: u32 = IPV6_MIN_MTU - IPV6_HEADER_LEN;

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion6Message(u8) {
        DstUnreachable  = 0x01,
        PktTooBig       = 0x02,
        TimeExceeded    = 0x03,
        ParamProblem    = 0x04,
        EchoRequest     = 0x80,
        EchoReply       = 0x81,
        MulticastListenerDiscoveryQuery        = 0x82,
        RouterSolicit   = 0x85,
        RouterAdvert    = 0x86,
        NeighborSolicit = 0x87,
        NeighborAdvert  = 0x88,
        Redirect        = 0x89,
        MulticastListenerDiscoveryReport       = 0x8f,
        RplControl      = 0x9b,
    }
}

impl InternetControlMessageProtocolVersion6Message {
  pub fn is_error(
    &self,
  ) -> core::result::Result<crate::explicit_answers::MessageKind, console_core_never::Never> {
    Ok(crate::explicit_answers::MessageKind::from(
      (u8::from(*self) & 0x80) != 0x80,
    ))
  }

  pub fn is_ndisc(
    &self,
  ) -> core::result::Result<crate::explicit_answers::NeighborDiscovery, console_core_never::Never>
  {
    Ok(crate::explicit_answers::NeighborDiscovery::from({
      match *self {
        InternetControlMessageProtocolVersion6Message::RouterSolicit
        | InternetControlMessageProtocolVersion6Message::RouterAdvert
        | InternetControlMessageProtocolVersion6Message::NeighborSolicit
        | InternetControlMessageProtocolVersion6Message::NeighborAdvert
        | InternetControlMessageProtocolVersion6Message::Redirect => true,
        InternetControlMessageProtocolVersion6Message::DstUnreachable
        | InternetControlMessageProtocolVersion6Message::PktTooBig
        | InternetControlMessageProtocolVersion6Message::TimeExceeded
        | InternetControlMessageProtocolVersion6Message::ParamProblem
        | InternetControlMessageProtocolVersion6Message::EchoRequest
        | InternetControlMessageProtocolVersion6Message::EchoReply
        | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery
        | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport
        | InternetControlMessageProtocolVersion6Message::RplControl
        | InternetControlMessageProtocolVersion6Message::Unknown(_) => false,
      }
    }))
  }

  pub fn is_mld(
    &self,
  ) -> core::result::Result<
    crate::explicit_answers::MulticastListenerDiscovery,
    console_core_never::Never,
  > {
    Ok(crate::explicit_answers::MulticastListenerDiscovery::from({
      match *self {
        InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery
        | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => true,
        InternetControlMessageProtocolVersion6Message::DstUnreachable
        | InternetControlMessageProtocolVersion6Message::PktTooBig
        | InternetControlMessageProtocolVersion6Message::TimeExceeded
        | InternetControlMessageProtocolVersion6Message::ParamProblem
        | InternetControlMessageProtocolVersion6Message::EchoRequest
        | InternetControlMessageProtocolVersion6Message::EchoReply
        | InternetControlMessageProtocolVersion6Message::RouterSolicit
        | InternetControlMessageProtocolVersion6Message::RouterAdvert
        | InternetControlMessageProtocolVersion6Message::NeighborSolicit
        | InternetControlMessageProtocolVersion6Message::NeighborAdvert
        | InternetControlMessageProtocolVersion6Message::Redirect
        | InternetControlMessageProtocolVersion6Message::RplControl
        | InternetControlMessageProtocolVersion6Message::Unknown(_) => false,
      }
    }))
  }
}

impl fmt::Display for InternetControlMessageProtocolVersion6Message {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion6Message::DstUnreachable => {
        write!(f, "destination unreachable")
      }
      InternetControlMessageProtocolVersion6Message::PktTooBig => write!(f, "packet too big"),
      InternetControlMessageProtocolVersion6Message::TimeExceeded => write!(f, "time exceeded"),
      InternetControlMessageProtocolVersion6Message::ParamProblem => {
        write!(f, "parameter problem")
      }
      InternetControlMessageProtocolVersion6Message::EchoReply => write!(f, "echo reply"),
      InternetControlMessageProtocolVersion6Message::EchoRequest => write!(f, "echo request"),
      InternetControlMessageProtocolVersion6Message::RouterSolicit => {
        write!(f, "router solicitation")
      }
      InternetControlMessageProtocolVersion6Message::RouterAdvert => {
        write!(f, "router advertisement")
      }
      InternetControlMessageProtocolVersion6Message::NeighborSolicit => {
        write!(f, "neighbor solicitation")
      }
      InternetControlMessageProtocolVersion6Message::NeighborAdvert => {
        write!(f, "neighbor advert")
      }
      InternetControlMessageProtocolVersion6Message::Redirect => write!(f, "redirect"),
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery => {
        write!(f, "multicast listener query")
      }
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => {
        write!(f, "multicast listener report")
      }
      InternetControlMessageProtocolVersion6Message::RplControl => {
        write!(f, "RPL control message")
      }
      InternetControlMessageProtocolVersion6Message::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion6DstUnreachable(u8) {
        NoRoute         = 0,
        AdminProhibit   = 1,
        BeyondScope     = 2,
        AddrUnreachable = 3,
        PortUnreachable = 4,
        FailedPolicy    = 5,
        RejectRoute     = 6
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion6DstUnreachable {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion6DstUnreachable::NoRoute => {
        write!(f, "no route to destination")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::AdminProhibit => write!(
        f,
        "communication with destination administratively prohibited"
      ),
      InternetControlMessageProtocolVersion6DstUnreachable::BeyondScope => {
        write!(f, "beyond scope of source address")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::AddrUnreachable => {
        write!(f, "address unreachable")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::PortUnreachable => {
        write!(f, "port unreachable")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::FailedPolicy => {
        write!(f, "source address failed ingress/egress policy")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::RejectRoute => {
        write!(f, "reject route to destination")
      }
      InternetControlMessageProtocolVersion6DstUnreachable::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion6ParamProblem(u8) {
        ErroneousHdrField  = 0,
        UnrecognizedNxtHdr = 1,
        UnrecognizedOption = 2
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion6ParamProblem {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion6ParamProblem::ErroneousHdrField => {
        write!(f, "erroneous header field.")
      }
      InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedNxtHdr => {
        write!(f, "unrecognized next header type.")
      }
      InternetControlMessageProtocolVersion6ParamProblem::UnrecognizedOption => {
        write!(f, "unrecognized IPv6 option.")
      }
      InternetControlMessageProtocolVersion6ParamProblem::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetControlMessageProtocolVersion6TimeExceeded(u8) {
        HopLimitExceeded    = 0,
        FragReassemExceeded = 1
    }
}

impl fmt::Display for InternetControlMessageProtocolVersion6TimeExceeded {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetControlMessageProtocolVersion6TimeExceeded::HopLimitExceeded => {
        write!(f, "hop limit exceeded in transit")
      }
      InternetControlMessageProtocolVersion6TimeExceeded::FragReassemExceeded => {
        write!(f, "fragment reassembly time exceeded")
      }
      InternetControlMessageProtocolVersion6TimeExceeded::Unknown(id) => write!(f, "{id}"),
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InternetControlMessageProtocolVersion6Packet<T: AsRef<[u8]>> {
  pub(super) buffer: T,
}

pub(super) mod field {
  use crate::wire::field::*;

  pub const TYPE: u32 = 0;
  pub const CODE: u32 = 1;
  pub const CHECKSUM: Field = 2..4;

  pub const UNUSED: Field = 4..8;
  pub const MTU: Field = 4..8;
  pub const POINTER: Field = 4..8;
  pub const ECHO_IDENT: Field = 4..6;
  pub const ECHO_SEQNO: Field = 6..8;

  pub const HEADER_END: u32 = 8;

  pub const CUR_HOP_LIMIT: u32 = 4;
  pub const ROUTER_FLAGS: u32 = 5;
  pub const ROUTER_LT: Field = 6..8;
  pub const REACHABLE_TM: Field = 8..12;
  pub const RETRANS_TM: Field = 12..16;

  pub const TARGET_ADDR: Field = 8..24;

  pub const NEIGH_FLAGS: u32 = 4;

  pub const DEST_ADDR: Field = 24..40;

  pub const MAX_RESP_CODE: Field = 4..6;
  pub const QUERY_RESV: Field = 6..8;
  pub const QUERY_MCAST_ADDR: Field = 8..24;
  pub const SQRV: u32 = 24;
  pub const QQIC: u32 = 25;
  pub const QUERY_NUM_SRCS: Field = 26..28;

  pub const RECORD_RESV: Field = 4..6;
  pub const NR_MCAST_RCRDS: Field = 6..8;

  pub const RECORD_TYPE: u32 = 0;
  pub const AUX_DATA_LEN: u32 = 1;
  pub const RECORD_NUM_SRCS: Field = 2..4;
  pub const RECORD_MCAST_ADDR: Field = 4..20;
}

impl<T: AsRef<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<
    InternetControlMessageProtocolVersion6Packet<T>,
    console_core_never::Never,
  > {
    Ok(InternetControlMessageProtocolVersion6Packet { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetControlMessageProtocolVersion6Packet<T>> {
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

    match len.cmp(&4) {
      core::cmp::Ordering::Less => {
        return Err(Error);
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    let Ok(msg_type) = self.msg_type();

    match msg_type {
      InternetControlMessageProtocolVersion6Message::DstUnreachable
      | InternetControlMessageProtocolVersion6Message::PktTooBig
      | InternetControlMessageProtocolVersion6Message::TimeExceeded
      | InternetControlMessageProtocolVersion6Message::ParamProblem
      | InternetControlMessageProtocolVersion6Message::EchoRequest
      | InternetControlMessageProtocolVersion6Message::EchoReply
      | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery
      | InternetControlMessageProtocolVersion6Message::RouterSolicit
      | InternetControlMessageProtocolVersion6Message::RouterAdvert
      | InternetControlMessageProtocolVersion6Message::NeighborSolicit
      | InternetControlMessageProtocolVersion6Message::NeighborAdvert
      | InternetControlMessageProtocolVersion6Message::Redirect
      | InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => {
        match crate::explicit_answers::Flag::from(
          len < field::HEADER_END
            || len < {
              let Ok(explicit_value) = self.header_len();
              explicit_value
            },
        ) {
          crate::explicit_answers::Flag::Set => {
            return Err(Error);
          }
          crate::explicit_answers::Flag::Clear => {}
        }
      }
      InternetControlMessageProtocolVersion6Message::RplControl => return Err(Error),
      InternetControlMessageProtocolVersion6Message::Unknown(_) => return Err(Error),
    }

    Ok(())
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn msg_type(
    &self,
  ) -> core::result::Result<
    InternetControlMessageProtocolVersion6Message,
    console_core_never::Never,
  > {
    let data = self.buffer.as_ref();

    Ok(InternetControlMessageProtocolVersion6Message::from({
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

  #[inline]
  pub fn pkt_too_big_mtu(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::MTU);
        part
      });
      explicit_value
    })
  }

  #[inline]
  pub fn param_problem_ptr(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::POINTER);
        part
      });
      explicit_value
    })
  }

  pub fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    let Ok(msg_type) = self.msg_type();

    Ok(match msg_type {
      InternetControlMessageProtocolVersion6Message::DstUnreachable => field::UNUSED.end,
      InternetControlMessageProtocolVersion6Message::PktTooBig => field::MTU.end,
      InternetControlMessageProtocolVersion6Message::TimeExceeded => field::UNUSED.end,
      InternetControlMessageProtocolVersion6Message::ParamProblem => field::POINTER.end,
      InternetControlMessageProtocolVersion6Message::EchoRequest => field::ECHO_SEQNO.end,
      InternetControlMessageProtocolVersion6Message::EchoReply => field::ECHO_SEQNO.end,
      InternetControlMessageProtocolVersion6Message::RouterSolicit => field::UNUSED.end,
      InternetControlMessageProtocolVersion6Message::RouterAdvert => field::RETRANS_TM.end,
      InternetControlMessageProtocolVersion6Message::NeighborSolicit => field::TARGET_ADDR.end,
      InternetControlMessageProtocolVersion6Message::NeighborAdvert => field::TARGET_ADDR.end,
      InternetControlMessageProtocolVersion6Message::Redirect => field::DEST_ADDR.end,
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery => {
        field::QUERY_NUM_SRCS.end
      }
      InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => {
        field::NR_MCAST_RCRDS.end
      }

      InternetControlMessageProtocolVersion6Message::RplControl
      | InternetControlMessageProtocolVersion6Message::Unknown(_) => field::CHECKSUM.end,
    })
  }

  pub fn verify_checksum(
    &self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> core::result::Result<crate::explicit_answers::ChecksumValidity, console_core_never::Never>
  {
    let data = self.buffer.as_ref();
    let Ok(pseudo_header_v6) = checksum::pseudo_header_v6(
      src_addr,
      dst_addr,
      InternetProtocol::InternetControlMessageProtocolVersion6,
      {
        let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
        length
      },
    );
    let Ok(combine) = checksum::combine(&[pseudo_header_v6, {
      let Ok(explicit_value) = checksum::data(data);
      explicit_value
    }]);

    Ok(crate::explicit_answers::ChecksumValidity::from(
      combine == !0,
    ))
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetControlMessageProtocolVersion6Packet<&'a T> {
  #[inline]
  pub fn payload(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();
    let Ok(header_len) = self.header_len();

    crate::slice_storage::region(data, header_len..)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetControlMessageProtocolVersion6Packet<T> {
  #[inline]
  pub fn set_msg_type(
    &mut self,
    value: InternetControlMessageProtocolVersion6Message,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
      crate::wire::internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6Message,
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
  pub fn clear_reserved(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(msg_type) = self.msg_type();

      match msg_type {
        InternetControlMessageProtocolVersion6Message::RouterSolicit
        | InternetControlMessageProtocolVersion6Message::NeighborSolicit
        | InternetControlMessageProtocolVersion6Message::NeighborAdvert
        | InternetControlMessageProtocolVersion6Message::Redirect => {
          let data = self.buffer.as_mut();
          let Ok(()) = NetworkEndian::write_u32(
            {
              let Ok(part) = crate::slice_storage::region_mut(data, field::UNUSED);
              part
            },
            0,
          );
        }
        InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryQuery => {
          let data = self.buffer.as_mut();
          let Ok(()) = NetworkEndian::write_u16(
            {
              let Ok(part) = crate::slice_storage::region_mut(data, field::QUERY_RESV);
              part
            },
            0,
          );

          {
            let octet = {
              let Ok(byte) = crate::slice_storage::byte(data, field::SQRV);
              byte
            } & 0xf;
            let Ok(()) = crate::slice_storage::put(data, field::SQRV, octet);
          };
        }
        InternetControlMessageProtocolVersion6Message::MulticastListenerDiscoveryReport => {
          let data = self.buffer.as_mut();
          let Ok(()) = NetworkEndian::write_u16(
            {
              let Ok(part) = crate::slice_storage::region_mut(data, field::RECORD_RESV);
              part
            },
            0,
          );
        }
        InternetControlMessageProtocolVersion6Message::DstUnreachable
        | InternetControlMessageProtocolVersion6Message::PktTooBig
        | InternetControlMessageProtocolVersion6Message::TimeExceeded
        | InternetControlMessageProtocolVersion6Message::ParamProblem
        | InternetControlMessageProtocolVersion6Message::EchoRequest
        | InternetControlMessageProtocolVersion6Message::EchoReply
        | InternetControlMessageProtocolVersion6Message::RouterAdvert
        | InternetControlMessageProtocolVersion6Message::RplControl
        | InternetControlMessageProtocolVersion6Message::Unknown(_) => {}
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

  #[inline]
  pub fn set_pkt_too_big_mtu(
    &mut self,
    value: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u32) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::MTU);
          part
        },
        value,
      );

      write_u32
    };

    Ok(())
  }

  #[inline]
  pub fn set_param_problem_ptr(
    &mut self,
    value: u32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(write_u32) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::POINTER);
          part
        },
        value,
      );

      write_u32
    };

    Ok(())
  }

  pub fn fill_checksum(
    &mut self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = self.set_checksum(0);
      let checksum = {
        let data = self.buffer.as_ref();
        let Ok(pseudo_header_v6) = checksum::pseudo_header_v6(
          src_addr,
          dst_addr,
          InternetProtocol::InternetControlMessageProtocolVersion6,
          {
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          },
        );
        let Ok(combine) = checksum::combine(&[pseudo_header_v6, {
          let Ok(explicit_value) = checksum::data(data);
          explicit_value
        }]);

        !combine
      };
      let Ok(set_checksum) = self.set_checksum(checksum);

      set_checksum
    };

    Ok(())
  }

  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(header_len) = self.header_len();
    let range = header_len..;
    let data = self.buffer.as_mut();

    crate::slice_storage::region_mut(data, range)
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for InternetControlMessageProtocolVersion6Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum InternetControlMessageProtocolVersion6Representation<'a> {
  DstUnreachable {
    reason: InternetControlMessageProtocolVersion6DstUnreachable,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  PktTooBig {
    mtu: u32,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  TimeExceeded {
    reason: InternetControlMessageProtocolVersion6TimeExceeded,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  ParamProblem {
    reason: InternetControlMessageProtocolVersion6ParamProblem,
    pointer: u32,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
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
  NeighborDiscovery(NeighborDiscoveryRepresentation<'a>),
  MulticastListenerDiscovery(MulticastListenerDiscoveryRepresentation<'a>),
}

impl<'a> InternetControlMessageProtocolVersion6Representation<'a> {
  pub fn parse<T>(
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    packet: &InternetControlMessageProtocolVersion6Packet<&'a T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<InternetControlMessageProtocolVersion6Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    fn create_packet_from_payload<'a, T>(
      packet: &InternetControlMessageProtocolVersion6Packet<&'a T>,
    ) -> Result<(&'a [u8], InternetProtocolVersion6Representation)>
    where
      T: AsRef<[u8]> + ?Sized,
    {
      let Ok(packet_payload) = packet.payload();
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(packet_payload.len());

      match length.cmp(&IPV6_HEADER_LEN) {
        core::cmp::Ordering::Less => return Err(Error),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
      }

      let Ok(ip_packet) = InternetProtocolVersion6Packet::new_unchecked(packet_payload);
      let Ok(header_len) = ip_packet.header_len();
      let payload = {
        let Ok(part) = crate::slice_storage::region(packet_payload, header_len..);
        part
      };
      let Ok(src_addr) = ip_packet.src_addr();
      let Ok(dst_addr) = ip_packet.dst_addr();
      let Ok(next_header) = ip_packet.next_header();
      let Ok(payload_len) = ip_packet.payload_len();
      let repr = InternetProtocolVersion6Representation {
        src_addr,
        dst_addr,
        next_header,
        payload_len: <u32 as ::core::convert::From<u16>>::from(payload_len),
        hop_limit: {
          let Ok(explicit_value) = ip_packet.hop_limit();
          explicit_value
        },
      };
      Ok((payload, repr))
    }

    {
      let match_value = {
        let Ok(rx) = checksum_caps
          .internet_control_message_protocol_version_6
          .rx();

        crate::explicit_answers::Flag::from(
          matches!(rx, crate::explicit_answers::ChecksumComputation::Computed)
            && !matches!(
              {
                let Ok(explicit_value) = packet.verify_checksum(src_addr, dst_addr);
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

    let Ok(packet_msg_type) = packet.msg_type();
    let Ok(msg_code) = packet.msg_code();

    match (packet_msg_type, msg_code) {
      (InternetControlMessageProtocolVersion6Message::DstUnreachable, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(
          InternetControlMessageProtocolVersion6Representation::DstUnreachable {
            reason: InternetControlMessageProtocolVersion6DstUnreachable::from(code),
            header: repr,
            data: payload,
          },
        )
      }
      (InternetControlMessageProtocolVersion6Message::PktTooBig, 0) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        let Ok(mtu) = packet.pkt_too_big_mtu();

        Ok(
          InternetControlMessageProtocolVersion6Representation::PktTooBig {
            mtu,
            header: repr,
            data: payload,
          },
        )
      }
      (InternetControlMessageProtocolVersion6Message::TimeExceeded, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(
          InternetControlMessageProtocolVersion6Representation::TimeExceeded {
            reason: InternetControlMessageProtocolVersion6TimeExceeded::from(code),
            header: repr,
            data: payload,
          },
        )
      }
      (InternetControlMessageProtocolVersion6Message::ParamProblem, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(
          InternetControlMessageProtocolVersion6Representation::ParamProblem {
            reason: InternetControlMessageProtocolVersion6ParamProblem::from(code),
            pointer: {
              let Ok(explicit_value) = packet.param_problem_ptr();
              explicit_value
            },
            header: repr,
            data: payload,
          },
        )
      }
      (InternetControlMessageProtocolVersion6Message::EchoRequest, 0) => {
        let Ok(ident) = packet.echo_ident();
        let Ok(seq_no) = packet.echo_seq_no();
        let Ok(data) = packet.payload();

        Ok(
          InternetControlMessageProtocolVersion6Representation::EchoRequest {
            ident,
            seq_no,
            data,
          },
        )
      }
      (InternetControlMessageProtocolVersion6Message::EchoReply, 0) => {
        let Ok(ident) = packet.echo_ident();
        let Ok(seq_no) = packet.echo_seq_no();
        let Ok(data) = packet.payload();

        Ok(
          InternetControlMessageProtocolVersion6Representation::EchoReply {
            ident,
            seq_no,
            data,
          },
        )
      }
      (msg_type, 0)
        if matches!(
          {
            let Ok(explicit_value) = msg_type.is_ndisc();
            explicit_value
          },
          crate::explicit_answers::NeighborDiscovery::NeighborDiscovery
        ) =>
      {
        NeighborDiscoveryRepresentation::parse(packet)
          .map(InternetControlMessageProtocolVersion6Representation::NeighborDiscovery)
      }
      (msg_type, 0)
        if matches!(
          {
            let Ok(explicit_value) = msg_type.is_mld();
            explicit_value
          },
          crate::explicit_answers::MulticastListenerDiscovery::MulticastListener
        ) =>
      {
        MulticastListenerDiscoveryRepresentation::parse(packet)
          .map(InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery)
      }
      _ => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      &InternetControlMessageProtocolVersion6Representation::DstUnreachable {
        header,
        data,
        ..
      }
      | &InternetControlMessageProtocolVersion6Representation::PktTooBig {
        header, data, ..
      }
      | &InternetControlMessageProtocolVersion6Representation::TimeExceeded {
        header,
        data,
        ..
      }
      | &InternetControlMessageProtocolVersion6Representation::ParamProblem {
        header,
        data,
        ..
      } => {
        let header_len = header.buffer_len()?;
        cmp::min(
          (::core::num::Wrapping(
            (::core::num::Wrapping(field::UNUSED.end) + ::core::num::Wrapping(header_len)).0,
          ) + ::core::num::Wrapping({
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          }))
          .0,
          MAX_ERROR_PACKET_LEN,
        )
      }
      &InternetControlMessageProtocolVersion6Representation::EchoRequest { data, .. }
      | &InternetControlMessageProtocolVersion6Representation::EchoReply { data, .. } => {
        (::core::num::Wrapping(field::ECHO_SEQNO.end)
          + ::core::num::Wrapping({
            let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
            length
          }))
        .0
      }
      &InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
        neighbor_discovery,
      ) => neighbor_discovery.buffer_len()?,
      &InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(
        multicast_listener_discovery,
      ) => multicast_listener_discovery.buffer_len()?,
    })
  }

  pub fn emit<T>(
    &self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> core::result::Result<(), console_core_never::Never>
  where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    {
      fn emit_contained_packet<T>(
        packet: &mut InternetControlMessageProtocolVersion6Packet<&mut T>,
        header: InternetProtocolVersion6Representation,
        data: &[u8],
      ) -> core::result::Result<(), console_core_never::Never>
      where
        T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
      {
        {
          let Ok(icmp_header_len) = packet.header_len();
          let Ok(payload_mut) = packet.payload_mut();
          let Ok(mut ip_packet) = InternetProtocolVersion6Packet::new_unchecked(payload_mut);
          let Ok(()) = header.emit(&mut ip_packet);
          let Ok(inner) = ip_packet.into_inner();
          let Ok(buffer_len) = header.buffer_len();
          let payload = {
            let Ok(part) = crate::slice_storage::region_mut(inner, buffer_len..);
            part
          };

          let payload_len = cmp::min(
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
              length
            },
            MAX_ERROR_PACKET_LEN
              .wrapping_sub(icmp_header_len)
              .wrapping_sub(IPV6_HEADER_LEN),
          );
          let Ok(()) = crate::slice_storage::copy(
            {
              let Ok(part) = crate::slice_storage::region_mut(payload, ..payload_len);
              part
            },
            {
              let Ok(part) = crate::slice_storage::region(data, ..payload_len);
              part
            },
          );
        };

        Ok(())
      }

      match *self {
        InternetControlMessageProtocolVersion6Representation::DstUnreachable {
          reason,
          header,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::DstUnreachable);
          let Ok(()) = packet.set_msg_code(<u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6DstUnreachable,
        >>::from(reason));

          let Ok(()) = emit_contained_packet(packet, header, data);
        }

        InternetControlMessageProtocolVersion6Representation::PktTooBig { mtu, header, data } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::PktTooBig);
          let Ok(()) = packet.set_msg_code(0);
          let Ok(()) = packet.set_pkt_too_big_mtu(mtu);

          let Ok(()) = emit_contained_packet(packet, header, data);
        }

        InternetControlMessageProtocolVersion6Representation::TimeExceeded {
          reason,
          header,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::TimeExceeded);
          let Ok(()) = packet.set_msg_code(<u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6TimeExceeded,
        >>::from(reason));

          let Ok(()) = emit_contained_packet(packet, header, data);
        }

        InternetControlMessageProtocolVersion6Representation::ParamProblem {
          reason,
          pointer,
          header,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::ParamProblem);
          let Ok(()) = packet.set_msg_code(<u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6ParamProblem,
        >>::from(reason));
          let Ok(()) = packet.set_param_problem_ptr(pointer);

          let Ok(()) = emit_contained_packet(packet, header, data);
        }

        InternetControlMessageProtocolVersion6Representation::EchoRequest {
          ident,
          seq_no,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::EchoRequest);
          let Ok(()) = packet.set_msg_code(0);
          let Ok(()) = packet.set_echo_ident(ident);
          let Ok(()) = packet.set_echo_seq_no(seq_no);
          let Ok(payload_mut) = packet.payload_mut();
          let data_len = cmp::min(
            {
              let Ok(length) =
                console_core_number_conversion::fitted::<_, u32>(payload_mut.len());
              length
            },
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
              length
            },
          );
          let Ok(packet_payload_mut) = packet.payload_mut();

          {
            let Ok(()) = crate::slice_storage::copy(
              {
                let Ok(part) = crate::slice_storage::region_mut(packet_payload_mut, ..data_len);
                part
              },
              {
                let Ok(part) = crate::slice_storage::region(data, ..data_len);
                part
              },
            );
          }
        }

        InternetControlMessageProtocolVersion6Representation::EchoReply {
          ident,
          seq_no,
          data,
        } => {
          let Ok(()) =
            packet.set_msg_type(InternetControlMessageProtocolVersion6Message::EchoReply);
          let Ok(()) = packet.set_msg_code(0);
          let Ok(()) = packet.set_echo_ident(ident);
          let Ok(()) = packet.set_echo_seq_no(seq_no);
          let Ok(payload_mut) = packet.payload_mut();
          let data_len = cmp::min(
            {
              let Ok(length) =
                console_core_number_conversion::fitted::<_, u32>(payload_mut.len());
              length
            },
            {
              let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
              length
            },
          );
          let Ok(packet_payload_mut) = packet.payload_mut();

          {
            let Ok(()) = crate::slice_storage::copy(
              {
                let Ok(part) = crate::slice_storage::region_mut(packet_payload_mut, ..data_len);
                part
              },
              {
                let Ok(part) = crate::slice_storage::region(data, ..data_len);
                part
              },
            );
          }
        }

        InternetControlMessageProtocolVersion6Representation::NeighborDiscovery(
          neighbor_discovery,
        ) => {
          let Ok(emit) = neighbor_discovery.emit(packet);

          emit
        }

        InternetControlMessageProtocolVersion6Representation::MulticastListenerDiscovery(
          multicast_listener_discovery,
        ) => {
          let Ok(emit) = multicast_listener_discovery.emit(packet);

          emit
        }
      }

      {
        let Ok(tx) = checksum_caps
          .internet_control_message_protocol_version_6
          .tx();

        match tx {
          crate::explicit_answers::ChecksumComputation::Computed => {
            let Ok(()) = packet.fill_checksum(src_addr, dst_addr);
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

#[cfg(test)]
mod test {
  use super::*;
  use crate::wire::{
    InternetProtocol, InternetProtocolVersion6Address, InternetProtocolVersion6Representation,
  };

  const MOCK_IP_ADDR_1: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
  const MOCK_IP_ADDR_2: InternetProtocolVersion6Address =
    InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);

  static ECHO_PACKET_BYTES: [u8; 12] = [
    0x80, 0x00, 0x19, 0xb3, 0x12, 0x34, 0xab, 0xcd, 0xaa, 0x00, 0x00, 0xff,
  ];

  static ECHO_PACKET_PAYLOAD: [u8; 4] = [0xaa, 0x00, 0x00, 0xff];

  static PKT_TOO_BIG_BYTES: [u8; 60] = [
    0x02, 0x00, 0x0f, 0xc9, 0x00, 0x00, 0x05, 0xdc, 0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11,
    0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x02, 0xbf, 0x00, 0x00, 0x35, 0x00, 0x0c, 0x12, 0x4d, 0xaa, 0x00, 0x00, 0xff,
  ];

  static PKT_TOO_BIG_IP_PAYLOAD: [u8; 52] = [
    0x60, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x11, 0x40, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xfe, 0x80, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xbf, 0x00, 0x00, 0x35, 0x00,
    0x0c, 0x12, 0x4d, 0xaa, 0x00, 0x00, 0xff,
  ];

  static PKT_TOO_BIG_UDP_PAYLOAD: [u8; 12] = [
    0xbf, 0x00, 0x00, 0x35, 0x00, 0x0c, 0x12, 0x4d, 0xaa, 0x00, 0x00, 0xff,
  ];
  fn echo_packet_repr() -> core::result::Result<
    InternetControlMessageProtocolVersion6Representation<'static>,
    console_core_never::Never,
  > {
    Ok(
      InternetControlMessageProtocolVersion6Representation::EchoRequest {
        ident: 0x1234,
        seq_no: 0xabcd,
        data: &ECHO_PACKET_PAYLOAD,
      },
    )
  }

  fn too_big_packet_repr() -> core::result::Result<
    InternetControlMessageProtocolVersion6Representation<'static>,
    console_core_never::Never,
  > {
    Ok(
      InternetControlMessageProtocolVersion6Representation::PktTooBig {
        mtu: 1500,
        header: InternetProtocolVersion6Representation {
          src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
          dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
          next_header: InternetProtocol::UserDatagramProtocol,
          payload_len: 12,
          hop_limit: 0x40,
        },
        data: &PKT_TOO_BIG_UDP_PAYLOAD,
      },
    )
  }

  #[test]
  fn test_echo_deconstruct() {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion6Message::EchoRequest
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x19b3);
    let Ok(echo_ident) = packet.echo_ident();
    assert_eq!(echo_ident, 0x1234);
    let Ok(echo_seq_no) = packet.echo_seq_no();
    assert_eq!(echo_seq_no, 0xabcd);
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_PAYLOAD)
    );
    let Ok(verify_checksum) = packet.verify_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
    let Ok(packet_msg_type) = packet.msg_type();
    let Ok(is_error) = packet_msg_type.is_error();
    assert!(!matches!(
      is_error,
      crate::explicit_answers::MessageKind::Error
    ));
  }

  #[test]
  fn test_echo_construct() {
    let mut bytes = vec![0xa5; 12];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(InternetControlMessageProtocolVersion6Message::EchoRequest);
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.set_echo_ident(0x1234);
    let Ok(()) = packet.set_echo_seq_no(0xabcd);
    let Ok(payload_mut) = packet.payload_mut();
    let Ok(()) = crate::slice_storage::copy(
      payload_mut,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_PAYLOAD),
    );
    let Ok(()) = packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_echo_repr_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES),
    );
    let repr = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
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

    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_too_big_deconstruct() {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES),
    );
    let Ok(msg_type) = packet.msg_type();
    assert_eq!(
      msg_type,
      InternetControlMessageProtocolVersion6Message::PktTooBig
    );
    let Ok(msg_code) = packet.msg_code();
    assert_eq!(msg_code, 0);
    let Ok(checksum) = packet.checksum();
    assert_eq!(checksum, 0x0fc9);
    let Ok(pkt_too_big_mtu) = packet.pkt_too_big_mtu();
    assert_eq!(pkt_too_big_mtu, 1500);
    let Ok(payload) = packet.payload();
    assert_eq!(
      payload,
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_IP_PAYLOAD)
    );
    let Ok(verify_checksum) = packet.verify_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    assert!(matches!(
      verify_checksum,
      crate::explicit_answers::ChecksumValidity::Valid
    ));
    let Ok(packet_msg_type) = packet.msg_type();
    let Ok(is_error) = packet_msg_type.is_error();
    assert!(matches!(
      is_error,
      crate::explicit_answers::MessageKind::Error
    ));
  }

  #[test]
  fn test_too_big_construct() {
    let mut bytes = vec![0xa5; 60];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = packet.set_msg_type(InternetControlMessageProtocolVersion6Message::PktTooBig);
    let Ok(()) = packet.set_msg_code(0);
    let Ok(()) = packet.set_pkt_too_big_mtu(1500);
    let Ok(payload_mut) = packet.payload_mut();

    {
      let Ok(()) = crate::slice_storage::copy(
        payload_mut,
        ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_IP_PAYLOAD),
      );
    };

    let Ok(()) = packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES)
    );
  }

  #[test]
  fn test_too_big_repr_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES),
    );
    let repr = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet,
      &ChecksumCapabilities::default(),
    )?;
    assert_eq!(repr, {
      let Ok(explicit_value) = too_big_packet_repr();
      explicit_value
    });
    Ok(())
  }

  #[test]
  fn test_too_big_emit() {
    let Ok(repr) = too_big_packet_repr();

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

    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(inner) = packet.into_inner();
    assert_eq!(
      &*inner,
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES)
    );
  }

  #[test]
  fn test_buffer_length_is_truncated_to_mtu() {
    let repr = InternetControlMessageProtocolVersion6Representation::PktTooBig {
      mtu: 1280,
      header: InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::UNSPECIFIED,
        dst_addr: InternetProtocolVersion6Address::UNSPECIFIED,
        next_header: InternetProtocol::TransmissionControlProtocol,
        hop_limit: 64,
        payload_len: 1280,
      },
      data: &vec![0; 9999],
    };
    let Ok(buffer_len) = repr.buffer_len();
    assert_eq!(buffer_len, u32::wrapping_sub(1280, IPV6_HEADER_LEN));
  }

  #[test]
  fn test_mtu_truncated_payload_roundtrip() -> ::core::result::Result<(), crate::wire::Error> {
    let ip_packet_repr = InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::UNSPECIFIED,
      dst_addr: InternetProtocolVersion6Address::UNSPECIFIED,
      next_header: InternetProtocol::TransmissionControlProtocol,
      hop_limit: 64,
      payload_len: u32::wrapping_sub(IPV6_MIN_MTU, IPV6_HEADER_LEN),
    };
    let Ok(mut ip_packet) = InternetProtocolVersion6Packet::new_unchecked(vec![
      0;
      {
        let Ok(native) = console_core_number_conversion::index(IPV6_MIN_MTU);
        native
      }
      .min(65535)
    ]);
    let Ok(()) = ip_packet_repr.emit(&mut ip_packet);

    let repr1 = InternetControlMessageProtocolVersion6Representation::PktTooBig {
      mtu: IPV6_MIN_MTU,
      header: ip_packet_repr,
      data: {
        let Ok(part) = crate::slice_storage::region(ip_packet.as_ref(), IPV6_HEADER_LEN..);
        part
      },
    };

    let repr1_2 = InternetControlMessageProtocolVersion6Representation::PktTooBig {
      mtu: IPV6_MIN_MTU,
      header: ip_packet_repr,

      data: {
        let Ok(part) = crate::slice_storage::region(
          ip_packet.as_ref(),
          IPV6_HEADER_LEN
            ..u32::wrapping_sub(
              {
                let Ok(explicit_value) = repr1.buffer_len();
                explicit_value
              },
              field::UNUSED.end,
            ),
        );
        part
      },
    };
    let mut data = vec![
      0;
      {
        let Ok(native) = console_core_number_conversion::index(MAX_ERROR_PACKET_LEN);
        native
      }
      .min(65535)
    ];
    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut data);
    let Ok(()) = repr1_2.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );

    let Ok(packet_2) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&data);
    let repr2 = InternetControlMessageProtocolVersion6Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet_2,
      &ChecksumCapabilities::default(),
    )?;

    assert_eq!(repr1_2, repr2);
    Ok(())
  }

  #[test]
  fn test_truncated_payload_ipv6_header_parse_fails() {
    let Ok(repr) = too_big_packet_repr();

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

    let Ok(mut packet) = InternetControlMessageProtocolVersion6Packet::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let Ok(truncated) = InternetControlMessageProtocolVersion6Packet::new_unchecked({
      let Ok(part) = crate::slice_storage::region(
        &bytes,
        ..u32::wrapping_sub(u32::wrapping_add(field::HEADER_END, IPV6_HEADER_LEN), 1),
      );
      part
    });
    let Ok(ignored) = ChecksumCapabilities::ignored();
    assert_eq!(
      InternetControlMessageProtocolVersion6Representation::parse(
        &MOCK_IP_ADDR_1,
        &MOCK_IP_ADDR_2,
        &truncated,
        &ignored,
      ),
      Err(Error)
    );
  }
}
