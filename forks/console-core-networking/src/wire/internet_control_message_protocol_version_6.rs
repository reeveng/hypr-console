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

/// Error packets must not exceed min MTU
const MAX_ERROR_PACKET_LEN: usize = IPV6_MIN_MTU - IPV6_HEADER_LEN;

enum_with_unknown! {
    /// Internet protocol control message type.
    pub enum Message(u8) {
        /// Destination Unreachable.
        DstUnreachable  = 0x01,
        /// Packet Too Big.
        PktTooBig       = 0x02,
        /// Time Exceeded.
        TimeExceeded    = 0x03,
        /// Parameter Problem.
        ParamProblem    = 0x04,
        /// Echo Request
        EchoRequest     = 0x80,
        /// Echo Reply
        EchoReply       = 0x81,
        /// Multicast Listener Query
        MulticastListenerDiscoveryQuery        = 0x82,
        /// Router Solicitation
        RouterSolicit   = 0x85,
        /// Router Advertisement
        RouterAdvert    = 0x86,
        /// Neighbor Solicitation
        NeighborSolicit = 0x87,
        /// Neighbor Advertisement
        NeighborAdvert  = 0x88,
        /// Redirect
        Redirect        = 0x89,
        /// Multicast Listener Report
        MulticastListenerDiscoveryReport       = 0x8f,
        /// RPL Control Message
        RplControl      = 0x9b,
    }
}

impl Message {
  /// Per [RFC 4443 § 2.1] ICMPv6 message types with the highest order
  /// bit set are informational messages while message types without
  /// the highest order bit set are error messages.
  ///
  /// [RFC 4443 § 2.1]: https://tools.ietf.org/html/rfc4443#section-2.1
  #[must_use]
  pub fn is_error(&self) -> bool {
    (u8::from(*self) & 0x80) != 0x80
  }

  /// Return a boolean value indicating if the given message type
  /// is an [NDISC] message type.
  ///
  /// [NDISC]: https://tools.ietf.org/html/rfc4861
  #[must_use]
  pub const fn is_ndisc(&self) -> bool {
    match *self {
      Message::RouterSolicit
      | Message::RouterAdvert
      | Message::NeighborSolicit
      | Message::NeighborAdvert
      | Message::Redirect => true,
      _ => false,
    }
  }

  /// Return a boolean value indicating if the given message type
  /// is an [MLD] message type.
  ///
  /// [MLD]: https://tools.ietf.org/html/rfc3810
  #[must_use]
  pub const fn is_mld(&self) -> bool {
    match *self {
      Message::MulticastListenerDiscoveryQuery | Message::MulticastListenerDiscoveryReport => {
        true
      }
      _ => false,
    }
  }
}

impl fmt::Display for Message {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      Message::DstUnreachable => write!(f, "destination unreachable"),
      Message::PktTooBig => write!(f, "packet too big"),
      Message::TimeExceeded => write!(f, "time exceeded"),
      Message::ParamProblem => write!(f, "parameter problem"),
      Message::EchoReply => write!(f, "echo reply"),
      Message::EchoRequest => write!(f, "echo request"),
      Message::RouterSolicit => write!(f, "router solicitation"),
      Message::RouterAdvert => write!(f, "router advertisement"),
      Message::NeighborSolicit => write!(f, "neighbor solicitation"),
      Message::NeighborAdvert => write!(f, "neighbor advert"),
      Message::Redirect => write!(f, "redirect"),
      Message::MulticastListenerDiscoveryQuery => write!(f, "multicast listener query"),
      Message::MulticastListenerDiscoveryReport => write!(f, "multicast listener report"),
      Message::RplControl => write!(f, "RPL control message"),
      Message::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for type "Destination Unreachable".
    pub enum DstUnreachable(u8) {
        /// No Route to destination.
        NoRoute         = 0,
        /// Communication with destination administratively prohibited.
        AdminProhibit   = 1,
        /// Beyond scope of source address.
        BeyondScope     = 2,
        /// Address unreachable.
        AddrUnreachable = 3,
        /// Port unreachable.
        PortUnreachable = 4,
        /// Source address failed ingress/egress policy.
        FailedPolicy    = 5,
        /// Reject route to destination.
        RejectRoute     = 6
    }
}

impl fmt::Display for DstUnreachable {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      DstUnreachable::NoRoute => write!(f, "no route to destination"),
      DstUnreachable::AdminProhibit => write!(
        f,
        "communication with destination administratively prohibited"
      ),
      DstUnreachable::BeyondScope => write!(f, "beyond scope of source address"),
      DstUnreachable::AddrUnreachable => write!(f, "address unreachable"),
      DstUnreachable::PortUnreachable => write!(f, "port unreachable"),
      DstUnreachable::FailedPolicy => {
        write!(f, "source address failed ingress/egress policy")
      }
      DstUnreachable::RejectRoute => write!(f, "reject route to destination"),
      DstUnreachable::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for the type "Parameter Problem".
    pub enum ParamProblem(u8) {
        /// Erroneous header field encountered.
        ErroneousHdrField  = 0,
        /// Unrecognized Next Header type encountered.
        UnrecognizedNxtHdr = 1,
        /// Unrecognized IPv6 option encountered.
        UnrecognizedOption = 2
    }
}

impl fmt::Display for ParamProblem {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      ParamProblem::ErroneousHdrField => write!(f, "erroneous header field."),
      ParamProblem::UnrecognizedNxtHdr => write!(f, "unrecognized next header type."),
      ParamProblem::UnrecognizedOption => write!(f, "unrecognized IPv6 option."),
      ParamProblem::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    /// Internet protocol control message subtype for the type "Time Exceeded".
    pub enum TimeExceeded(u8) {
        /// Hop limit exceeded in transit.
        HopLimitExceeded    = 0,
        /// Fragment reassembly time exceeded.
        FragReassemExceeded = 1
    }
}

impl fmt::Display for TimeExceeded {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      TimeExceeded::HopLimitExceeded => write!(f, "hop limit exceeded in transit"),
      TimeExceeded::FragReassemExceeded => write!(f, "fragment reassembly time exceeded"),
      TimeExceeded::Unknown(id) => write!(f, "{id}"),
    }
  }
}

/// A read/write wrapper around an Internet Control Message Protocol version 6 packet buffer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Packet<T: AsRef<[u8]>> {
  pub(super) buffer: T,
}

pub(super) mod field {
  use crate::wire::field::*;

  pub const TYPE: usize = 0;
  pub const CODE: usize = 1;
  pub const CHECKSUM: Field = 2..4;

  pub const UNUSED: Field = 4..8;
  pub const MTU: Field = 4..8;
  pub const POINTER: Field = 4..8;
  pub const ECHO_IDENT: Field = 4..6;
  pub const ECHO_SEQNO: Field = 6..8;

  pub const HEADER_END: usize = 8;

  pub const CUR_HOP_LIMIT: usize = 4;
  pub const ROUTER_FLAGS: usize = 5;
  pub const ROUTER_LT: Field = 6..8;
  pub const REACHABLE_TM: Field = 8..12;
  pub const RETRANS_TM: Field = 12..16;

  pub const TARGET_ADDR: Field = 8..24;

  pub const NEIGH_FLAGS: usize = 4;

  pub const DEST_ADDR: Field = 24..40;

  pub const MAX_RESP_CODE: Field = 4..6;
  pub const QUERY_RESV: Field = 6..8;
  pub const QUERY_MCAST_ADDR: Field = 8..24;
  pub const SQRV: usize = 24;
  pub const QQIC: usize = 25;
  pub const QUERY_NUM_SRCS: Field = 26..28;

  pub const RECORD_RESV: Field = 4..6;
  pub const NR_MCAST_RCRDS: Field = 6..8;

  pub const RECORD_TYPE: usize = 0;
  pub const AUX_DATA_LEN: usize = 1;
  pub const RECORD_NUM_SRCS: Field = 2..4;
  pub const RECORD_MCAST_ADDR: Field = 4..20;
}

impl<T: AsRef<[u8]>> Packet<T> {
  /// Imbue a raw octet buffer with ICMPv6 packet structure.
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

    match { ::core::primitive::bool::then_some(len < 4, ()) } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match self.msg_type() {
      Message::DstUnreachable
      | Message::PktTooBig
      | Message::TimeExceeded
      | Message::ParamProblem
      | Message::EchoRequest
      | Message::EchoReply
      | Message::MulticastListenerDiscoveryQuery
      | Message::RouterSolicit
      | Message::RouterAdvert
      | Message::NeighborSolicit
      | Message::NeighborAdvert
      | Message::Redirect
      | Message::MulticastListenerDiscoveryReport => {
        match {
          ::core::primitive::bool::then_some(
            len < field::HEADER_END || len < self.header_len(),
            (),
          )
        } {
          ::core::option::Option::Some(()) => {
            return Err(Error);
          }
          ::core::option::Option::None => {}
        }
      }
      Message::RplControl => return Err(Error),
      Message::Unknown(_) => return Err(Error),
    }

    Ok(())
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

  /// Return the message code field.
  #[inline]
  #[must_use]
  pub fn msg_code(&self) -> u8 {
    let data = self.buffer.as_ref();
    data[field::CODE]
  }

  /// Return the checksum field.
  #[inline]
  #[must_use]
  pub fn checksum(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::CHECKSUM])
  }

  /// Return the identifier field (for echo request and reply packets).
  #[inline]
  #[must_use]
  pub fn echo_ident(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::ECHO_IDENT])
  }

  /// Return the sequence number field (for echo request and reply packets).
  #[inline]
  #[must_use]
  pub fn echo_seq_no(&self) -> u16 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u16(&data[field::ECHO_SEQNO])
  }

  /// Return the MTU field (for packet too big messages).
  #[inline]
  #[must_use]
  pub fn pkt_too_big_mtu(&self) -> u32 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u32(&data[field::MTU])
  }

  /// Return the pointer field (for parameter problem messages).
  #[inline]
  #[must_use]
  pub fn param_problem_ptr(&self) -> u32 {
    let data = self.buffer.as_ref();
    NetworkEndian::read_u32(&data[field::POINTER])
  }

  /// Return the header length. The result depends on the value of
  /// the message type field.
  #[must_use]
  pub fn header_len(&self) -> usize {
    match self.msg_type() {
      Message::DstUnreachable => field::UNUSED.end,
      Message::PktTooBig => field::MTU.end,
      Message::TimeExceeded => field::UNUSED.end,
      Message::ParamProblem => field::POINTER.end,
      Message::EchoRequest => field::ECHO_SEQNO.end,
      Message::EchoReply => field::ECHO_SEQNO.end,
      Message::RouterSolicit => field::UNUSED.end,
      Message::RouterAdvert => field::RETRANS_TM.end,
      Message::NeighborSolicit => field::TARGET_ADDR.end,
      Message::NeighborAdvert => field::TARGET_ADDR.end,
      Message::Redirect => field::DEST_ADDR.end,
      Message::MulticastListenerDiscoveryQuery => field::QUERY_NUM_SRCS.end,
      Message::MulticastListenerDiscoveryReport => field::NR_MCAST_RCRDS.end,

      _ => field::CHECKSUM.end,
    }
  }

  /// Validate the header checksum.
  ///
  /// # Fuzzing
  /// This function always returns `true` when fuzzing.
  #[must_use]
  pub fn verify_checksum(
    &self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
  ) -> bool {
    match ::core::primitive::bool::then_some(false, ()) {
      ::core::option::Option::Some(()) => {
        return true;
      }
      ::core::option::Option::None => {}
    }

    let data = self.buffer.as_ref();
    checksum::combine(&[
      checksum::pseudo_header_v6(
        src_addr,
        dst_addr,
        InternetProtocol::InternetControlMessageProtocolVersion6,
        data.len() as u32,
      ),
      checksum::data(data),
    ]) == !0
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> Packet<&'a T> {
  /// Return a pointer to the type-specific data.
  #[inline]
  #[must_use]
  pub fn payload(&self) -> &'a [u8] {
    let data = self.buffer.as_ref();
    &data[self.header_len()..]
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> Packet<T> {
  /// Set the message type field.
  #[inline]
  pub fn set_msg_type(&mut self, value: Message) {
    let data = self.buffer.as_mut();
    data[field::TYPE] = <::core::primitive::u8 as ::core::convert::From<
      crate::wire::internet_control_message_protocol_version_6::Message,
    >>::from(value)
  }

  /// Set the message code field.
  #[inline]
  pub fn set_msg_code(&mut self, value: u8) {
    let data = self.buffer.as_mut();
    data[field::CODE] = value
  }

  /// Clear any reserved fields in the message header.
  ///
  /// # Panics
  /// This function panics if the message type has not been set.
  /// See [set_msg_type].
  ///
  /// [set_msg_type]: #method.set_msg_type
  #[inline]
  pub fn clear_reserved(&mut self) {
    match self.msg_type() {
      Message::RouterSolicit
      | Message::NeighborSolicit
      | Message::NeighborAdvert
      | Message::Redirect => {
        let data = self.buffer.as_mut();
        NetworkEndian::write_u32(&mut data[field::UNUSED], 0);
      }
      Message::MulticastListenerDiscoveryQuery => {
        let data = self.buffer.as_mut();
        NetworkEndian::write_u16(&mut data[field::QUERY_RESV], 0);
        data[field::SQRV] &= 0xf;
      }
      Message::MulticastListenerDiscoveryReport => {
        let data = self.buffer.as_mut();
        NetworkEndian::write_u16(&mut data[field::RECORD_RESV], 0);
      }
      ty => panic!("Message type `{ty}` does not have any reserved fields."),
    }
  }

  #[inline]
  pub fn set_checksum(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::CHECKSUM], value)
  }

  /// Set the identifier field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  pub fn set_echo_ident(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::ECHO_IDENT], value)
  }

  /// Set the sequence number field (for echo request and reply packets).
  ///
  /// # Panics
  /// This function may panic if this packet is not an echo request or reply packet.
  #[inline]
  pub fn set_echo_seq_no(&mut self, value: u16) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u16(&mut data[field::ECHO_SEQNO], value)
  }

  /// Set the MTU field (for packet too big messages).
  ///
  /// # Panics
  /// This function may panic if this packet is not an packet too big packet.
  #[inline]
  pub fn set_pkt_too_big_mtu(&mut self, value: u32) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::MTU], value)
  }

  /// Set the pointer field (for parameter problem messages).
  ///
  /// # Panics
  /// This function may panic if this packet is not a parameter problem message.
  #[inline]
  pub fn set_param_problem_ptr(&mut self, value: u32) {
    let data = self.buffer.as_mut();
    NetworkEndian::write_u32(&mut data[field::POINTER], value)
  }

  /// Compute and fill in the header checksum.
  pub fn fill_checksum(
    &mut self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
  ) {
    self.set_checksum(0);
    let checksum = {
      let data = self.buffer.as_ref();
      !checksum::combine(&[
        checksum::pseudo_header_v6(
          src_addr,
          dst_addr,
          InternetProtocol::InternetControlMessageProtocolVersion6,
          data.len() as u32,
        ),
        checksum::data(data),
      ])
    };
    self.set_checksum(checksum)
  }

  /// Return a mutable pointer to the type-specific data.
  #[inline]
  pub fn payload_mut(&mut self) -> &mut [u8] {
    let range = self.header_len()..;
    let data = self.buffer.as_mut();
    &mut data[range]
  }
}

impl<T: AsRef<[u8]>> AsRef<[u8]> for Packet<T> {
  fn as_ref(&self) -> &[u8] {
    self.buffer.as_ref()
  }
}

/// A high-level representation of an Internet Control Message Protocol version 6 packet header.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Representation<'a> {
  DstUnreachable {
    reason: DstUnreachable,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  PktTooBig {
    mtu: u32,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  TimeExceeded {
    reason: TimeExceeded,
    header: InternetProtocolVersion6Representation,
    data: &'a [u8],
  },
  ParamProblem {
    reason: ParamProblem,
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

impl<'a> Representation<'a> {
  /// Parse an Internet Control Message Protocol version 6 packet and return
  /// a high-level representation.
  pub fn parse<T>(
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    packet: &Packet<&'a T>,
    checksum_caps: &ChecksumCapabilities,
  ) -> Result<Representation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    packet.check_len()?;

    fn create_packet_from_payload<'a, T>(
      packet: &Packet<&'a T>,
    ) -> Result<(&'a [u8], InternetProtocolVersion6Representation)>
    where
      T: AsRef<[u8]> + ?Sized,
    {
      let ip_packet = match {
        ::core::primitive::bool::then_some(packet.payload().len() >= IPV6_HEADER_LEN, ())
      } {
        ::core::option::Option::Some(()) => {
          InternetProtocolVersion6Packet::new_unchecked(packet.payload())
        }
        ::core::option::Option::None => {
          return Err(Error);
        }
      };

      let payload = &packet.payload()[ip_packet.header_len()..];
      let repr = InternetProtocolVersion6Representation {
        src_addr: ip_packet.src_addr(),
        dst_addr: ip_packet.dst_addr(),
        next_header: ip_packet.next_header(),
        payload_len: <::core::primitive::usize as ::core::convert::From<
          ::core::primitive::u16,
        >>::from(ip_packet.payload_len()),
        hop_limit: ip_packet.hop_limit(),
      };
      Ok((payload, repr))
    }

    match {
      ::core::primitive::bool::then_some(
        checksum_caps
          .internet_control_message_protocol_version_6
          .rx()
          && !packet.verify_checksum(src_addr, dst_addr),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        return Err(Error);
      }
      ::core::option::Option::None => {}
    }

    match (packet.msg_type(), packet.msg_code()) {
      (Message::DstUnreachable, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(Representation::DstUnreachable {
          reason: DstUnreachable::from(code),
          header: repr,
          data: payload,
        })
      }
      (Message::PktTooBig, 0) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(Representation::PktTooBig {
          mtu: packet.pkt_too_big_mtu(),
          header: repr,
          data: payload,
        })
      }
      (Message::TimeExceeded, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(Representation::TimeExceeded {
          reason: TimeExceeded::from(code),
          header: repr,
          data: payload,
        })
      }
      (Message::ParamProblem, code) => {
        let (payload, repr) = create_packet_from_payload(packet)?;
        Ok(Representation::ParamProblem {
          reason: ParamProblem::from(code),
          pointer: packet.param_problem_ptr(),
          header: repr,
          data: payload,
        })
      }
      (Message::EchoRequest, 0) => Ok(Representation::EchoRequest {
        ident: packet.echo_ident(),
        seq_no: packet.echo_seq_no(),
        data: packet.payload(),
      }),
      (Message::EchoReply, 0) => Ok(Representation::EchoReply {
        ident: packet.echo_ident(),
        seq_no: packet.echo_seq_no(),
        data: packet.payload(),
      }),
      (msg_type, 0) if msg_type.is_ndisc() => {
        NeighborDiscoveryRepresentation::parse(packet).map(Representation::NeighborDiscovery)
      }
      (msg_type, 0) if msg_type.is_mld() => {
        MulticastListenerDiscoveryRepresentation::parse(packet)
          .map(Representation::MulticastListenerDiscovery)
      }
      _ => Err(Error),
    }
  }

  /// Return the length of a packet that will be emitted from this high-level representation.
  #[must_use]
  pub fn buffer_len(&self) -> usize {
    match self {
      &Representation::DstUnreachable { header, data, .. }
      | &Representation::PktTooBig { header, data, .. }
      | &Representation::TimeExceeded { header, data, .. }
      | &Representation::ParamProblem { header, data, .. } => cmp::min(
        field::UNUSED.end + header.buffer_len() + data.len(),
        MAX_ERROR_PACKET_LEN,
      ),
      &Representation::EchoRequest { data, .. } | &Representation::EchoReply { data, .. } => {
        field::ECHO_SEQNO.end + data.len()
      }
      &Representation::NeighborDiscovery(neighbor_discovery) => neighbor_discovery.buffer_len(),
      &Representation::MulticastListenerDiscovery(multicast_listener_discovery) => {
        multicast_listener_discovery.buffer_len()
      }
    }
  }

  /// Emit a high-level representation into an Internet Control Message Protocol version 6
  /// packet.
  pub fn emit<T>(
    &self,
    src_addr: &InternetProtocolVersion6Address,
    dst_addr: &InternetProtocolVersion6Address,
    packet: &mut Packet<&mut T>,
    checksum_caps: &ChecksumCapabilities,
  ) where
    T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
  {
    fn emit_contained_packet<T>(
      packet: &mut Packet<&mut T>,
      header: InternetProtocolVersion6Representation,
      data: &[u8],
    ) where
      T: AsRef<[u8]> + AsMut<[u8]> + ?Sized,
    {
      let icmp_header_len = packet.header_len();
      let mut ip_packet = InternetProtocolVersion6Packet::new_unchecked(packet.payload_mut());
      header.emit(&mut ip_packet);
      let payload = &mut ip_packet.into_inner()[header.buffer_len()..];

      let payload_len = cmp::min(
        data.len(),
        MAX_ERROR_PACKET_LEN - icmp_header_len - IPV6_HEADER_LEN,
      );
      payload[..payload_len].copy_from_slice(&data[..payload_len]);
    }

    match *self {
      Representation::DstUnreachable {
        reason,
        header,
        data,
      } => {
        packet.set_msg_type(Message::DstUnreachable);
        packet.set_msg_code(<::core::primitive::u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::DstUnreachable,
        >>::from(reason));

        emit_contained_packet(packet, header, data);
      }

      Representation::PktTooBig { mtu, header, data } => {
        packet.set_msg_type(Message::PktTooBig);
        packet.set_msg_code(0);
        packet.set_pkt_too_big_mtu(mtu);

        emit_contained_packet(packet, header, data);
      }

      Representation::TimeExceeded {
        reason,
        header,
        data,
      } => {
        packet.set_msg_type(Message::TimeExceeded);
        packet.set_msg_code(<::core::primitive::u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::TimeExceeded,
        >>::from(reason));

        emit_contained_packet(packet, header, data);
      }

      Representation::ParamProblem {
        reason,
        pointer,
        header,
        data,
      } => {
        packet.set_msg_type(Message::ParamProblem);
        packet.set_msg_code(<::core::primitive::u8 as ::core::convert::From<
          crate::wire::internet_control_message_protocol_version_6::ParamProblem,
        >>::from(reason));
        packet.set_param_problem_ptr(pointer);

        emit_contained_packet(packet, header, data);
      }

      Representation::EchoRequest {
        ident,
        seq_no,
        data,
      } => {
        packet.set_msg_type(Message::EchoRequest);
        packet.set_msg_code(0);
        packet.set_echo_ident(ident);
        packet.set_echo_seq_no(seq_no);
        let data_len = cmp::min(packet.payload_mut().len(), data.len());
        packet.payload_mut()[..data_len].copy_from_slice(&data[..data_len])
      }

      Representation::EchoReply {
        ident,
        seq_no,
        data,
      } => {
        packet.set_msg_type(Message::EchoReply);
        packet.set_msg_code(0);
        packet.set_echo_ident(ident);
        packet.set_echo_seq_no(seq_no);
        let data_len = cmp::min(packet.payload_mut().len(), data.len());
        packet.payload_mut()[..data_len].copy_from_slice(&data[..data_len])
      }

      Representation::NeighborDiscovery(neighbor_discovery) => neighbor_discovery.emit(packet),

      Representation::MulticastListenerDiscovery(multicast_listener_discovery) => {
        multicast_listener_discovery.emit(packet)
      }
    }

    match {
      ::core::primitive::bool::then_some(
        checksum_caps
          .internet_control_message_protocol_version_6
          .tx(),
        (),
      )
    } {
      ::core::option::Option::Some(()) => {
        packet.fill_checksum(src_addr, dst_addr);
      }
      ::core::option::Option::None => {
        packet.set_checksum(0);
      }
    }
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

  #[must_use]
  fn echo_packet_repr() -> Representation<'static> {
    Representation::EchoRequest {
      ident: 0x1234,
      seq_no: 0xabcd,
      data: &ECHO_PACKET_PAYLOAD,
    }
  }

  #[must_use]
  fn too_big_packet_repr() -> Representation<'static> {
    Representation::PktTooBig {
      mtu: 1500,
      header: InternetProtocolVersion6Representation {
        src_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        dst_addr: InternetProtocolVersion6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2),
        next_header: InternetProtocol::UserDatagramProtocol,
        payload_len: 12,
        hop_limit: 0x40,
      },
      data: &PKT_TOO_BIG_UDP_PAYLOAD,
    }
  }

  #[test]
  fn test_echo_deconstruct() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES));
    assert_eq!(packet.msg_type(), Message::EchoRequest);
    assert_eq!(packet.msg_code(), 0);
    assert_eq!(packet.checksum(), 0x19b3);
    assert_eq!(packet.echo_ident(), 0x1234);
    assert_eq!(packet.echo_seq_no(), 0xabcd);
    assert_eq!(
      packet.payload(),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_PAYLOAD)
    );
    assert!(packet.verify_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2));
    assert!(!packet.msg_type().is_error());
  }

  #[test]
  fn test_echo_construct() {
    let mut bytes = vec![0xa5; 12];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::EchoRequest);
    packet.set_msg_code(0);
    packet.set_echo_ident(0x1234);
    packet.set_echo_seq_no(0xabcd);
    packet
      .payload_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_PAYLOAD));
    packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_echo_repr_parse() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES));
    let repr = Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet,
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(repr, echo_packet_repr());
  }

  #[test]
  fn test_echo_emit() {
    let repr = echo_packet_repr();
    let mut bytes = vec![0xa5; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&ECHO_PACKET_BYTES)
    );
  }

  #[test]
  fn test_too_big_deconstruct() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES));
    assert_eq!(packet.msg_type(), Message::PktTooBig);
    assert_eq!(packet.msg_code(), 0);
    assert_eq!(packet.checksum(), 0x0fc9);
    assert_eq!(packet.pkt_too_big_mtu(), 1500);
    assert_eq!(
      packet.payload(),
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_IP_PAYLOAD)
    );
    assert!(packet.verify_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2));
    assert!(packet.msg_type().is_error());
  }

  #[test]
  fn test_too_big_construct() {
    let mut bytes = vec![0xa5; 60];
    let mut packet = Packet::new_unchecked(&mut bytes);
    packet.set_msg_type(Message::PktTooBig);
    packet.set_msg_code(0);
    packet.set_pkt_too_big_mtu(1500);
    packet
      .payload_mut()
      .copy_from_slice(::core::convert::AsRef::<[_]>::as_ref(
        &PKT_TOO_BIG_IP_PAYLOAD,
      ));
    packet.fill_checksum(&MOCK_IP_ADDR_1, &MOCK_IP_ADDR_2);
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES)
    );
  }

  #[test]
  fn test_too_big_repr_parse() {
    let packet = Packet::new_unchecked(::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES));
    let repr = Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet,
      &ChecksumCapabilities::default(),
    )
    .unwrap();
    assert_eq!(repr, too_big_packet_repr());
  }

  #[test]
  fn test_too_big_emit() {
    let repr = too_big_packet_repr();
    let mut bytes = vec![0xa5; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    assert_eq!(
      &*packet.into_inner(),
      ::core::convert::AsRef::<[_]>::as_ref(&PKT_TOO_BIG_BYTES)
    );
  }

  #[test]
  fn test_buffer_length_is_truncated_to_mtu() {
    let repr = Representation::PktTooBig {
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
    assert_eq!(repr.buffer_len(), 1280 - IPV6_HEADER_LEN);
  }

  #[test]
  fn test_mtu_truncated_payload_roundtrip() {
    let ip_packet_repr = InternetProtocolVersion6Representation {
      src_addr: InternetProtocolVersion6Address::UNSPECIFIED,
      dst_addr: InternetProtocolVersion6Address::UNSPECIFIED,
      next_header: InternetProtocol::TransmissionControlProtocol,
      hop_limit: 64,
      payload_len: IPV6_MIN_MTU - IPV6_HEADER_LEN,
    };
    let mut ip_packet = InternetProtocolVersion6Packet::new_unchecked(vec![0; IPV6_MIN_MTU]);
    ip_packet_repr.emit(&mut ip_packet);

    let repr1 = Representation::PktTooBig {
      mtu: IPV6_MIN_MTU as u32,
      header: ip_packet_repr,
      data: &ip_packet.as_ref()[IPV6_HEADER_LEN..],
    };

    let repr1_2 = Representation::PktTooBig {
      mtu: IPV6_MIN_MTU as u32,
      header: ip_packet_repr,
      data: &ip_packet.as_ref()[IPV6_HEADER_LEN..repr1.buffer_len() - field::UNUSED.end],
    };
    let mut data = vec![0; MAX_ERROR_PACKET_LEN];
    let mut packet = Packet::new_unchecked(&mut data);
    repr1_2.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );

    let packet_2 = Packet::new_unchecked(&data);
    let repr2 = Representation::parse(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &packet_2,
      &ChecksumCapabilities::default(),
    )
    .unwrap();

    assert_eq!(repr1_2, repr2);
  }

  #[test]
  fn test_truncated_payload_ipv6_header_parse_fails() {
    let repr = too_big_packet_repr();
    let mut bytes = vec![0xa5; repr.buffer_len()];
    let mut packet = Packet::new_unchecked(&mut bytes);
    repr.emit(
      &MOCK_IP_ADDR_1,
      &MOCK_IP_ADDR_2,
      &mut packet,
      &ChecksumCapabilities::default(),
    );
    let packet = Packet::new_unchecked(&bytes[..field::HEADER_END + IPV6_HEADER_LEN - 1]);
    assert!(
      Representation::parse(
        &MOCK_IP_ADDR_1,
        &MOCK_IP_ADDR_2,
        &packet,
        &ChecksumCapabilities::ignored(),
      )
      .is_err()
    );
  }
}
